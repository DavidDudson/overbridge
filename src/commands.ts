import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { getRepo } from "./config";
import * as git from "./git";
import { type ProjectConfig } from "./project-config";
import { loadRepoConfig, loadRootLayers } from "./config-read";
import { noUnsavedWork, refreshTop } from "./top";
import { isOrchestrationTab, orchestrationRemoveMessage } from "./orchestration";
import { isOrphan, strayFiles, worktreesIn } from "./orphan";
import { clearSubagents } from "./agent-state";
import { clearBatch } from "./change-proposal-store";
import { currentWorkspace, isInside, metaDir, NAME_RE, worktreePath, wsDir } from "./paths";
import { type HookContext, runHooks, runHooksReport } from "./hooks";
import { scaffold } from "./scaffold";
import { defaultMux } from "./mux";
import { trustFolder, untrustFolder } from "./claude-trust";
import { shellInvocation } from "./shell";
import { chain, cover, displayStacks, hasGhStack, localStacks, remoteStack, type Stack, stackOf } from "./stack";
import { agentOf, type Claim, claimOwner, holderNote, getWorkspace, readState, withState, type WorkspaceState } from "./state";
import { AgentKind } from "./agent-kind";
import { agyTrust, agyUntrust } from "./agy";
import { errorMessage, exec, fail, log, must } from "./util";
import { type AgentLaunch, layerLaunch } from "./agent-launch";
import { ancestry, stopLauncherProcs } from "./agent-supervisor";
import { listEnvProcs, pidAlive, readProc } from "./proc";
import { stopWorkspaceProcs } from "./reap";
import { dropScratchTrees } from "./scratch-tree";

/** What a workspace really holds in `repo`: its claim, its worktree head, and the stacks of either. */
export const holdings = (repo: string, stacks: Stack[]) => (ws: string, c: Claim) =>
  cover(stacks, [c.branch, git.currentBranch(worktreePath(ws, repo))], [c.pr]);

export function requireWs(explicit?: string): string {
  const ws = explicit ?? currentWorkspace();

  if (!ws) fail("not inside a workspace; cd into one or pass --ws <name>");
  getWorkspace(readState(), ws);

  return ws;
}

/** Create workspace `name` holding a worktree of each of `repos`, running `agent` (else the root config's default), with zero-comments mode as `zeroComments` says (unset follows each repo's config). */
export function createWorkspace(name: string, repos: string[], agent: AgentKind = loadRootLayers().agent, zeroComments?: boolean) {
  const state = readState();

  if (!NAME_RE.test(name)) fail(`invalid workspace name '${name}'`);

  if (state.workspaces[name] || existsSync(wsDir(name))) fail(`workspace '${name}' already exists`);

  for (const r of repos) getRepo(r);
  clearBatch(metaDir(), name);
  mkdirSync(wsDir(name), { recursive: true });
  trustFolder(wsDir(name));

  if (agent === AgentKind.Agy) agyTrust(wsDir(name));
  withState((s) => {
    const record: WorkspaceState = { created: new Date().toISOString(), repos: {} };

    if (agent !== AgentKind.Claude) record.agent = agent;

    if (zeroComments !== undefined) record.zeroComments = zeroComments;
    s.workspaces[name] = record;
  });
  scaffold(name);

  for (const r of repos) addRepo(r, name);
}

function addRepo(repo: string, wsOpt?: string) {
  const ws = requireWs(wsOpt);
  const spec = getRepo(repo);

  if (getWorkspace(readState(), ws).repos[repo]) fail(`${repo} is already in ${ws}`);
  const path = worktreePath(ws, repo);

  if (existsSync(path)) fail(`${path} already exists`);
  log(`adding ${repo} to ${ws}`);
  git.addWorktree(spec, path);
  withState((s) => {
    getWorkspace(s, ws).repos[repo] = {};
  });
  warnShellLeak(ws, repo);
  scaffold(ws);
  runHooks("post-add", { ws, repo });
}

/** Which repo's dev shell the workspace's agent was launched in, if any (written by `claude()`). */
const agentShellFile = (ws: string) => join(metaDir(), "agent", `${ws}.shell`);
const agentShell = (ws: string) => (existsSync(agentShellFile(ws)) ? readFileSync(agentShellFile(ws), "utf8").trim() : undefined);

/** A repo added to a workspace whose agent runs inside another repo's shell: that env leaks into the agent. */
function warnShellLeak(ws: string, added: string) {
  const inside = agentShell(ws);

  if (!inside || inside === added) return;
  log(
    `warning: the agent in ${ws} runs inside ${inside}'s dev shell, so that env leaks into work on ${added}. ` +
      `Use \`overbridge shell ${added} -- <cmd>\` for ${added}'s own tools.`,
  );
}

/** Fails when removing `ws` would lose uncommitted, unpushed or unmerged work. */
function refuseUnsavedWork(ws: string, w: WorkspaceState) {
  const dirty = Object.keys(w.repos).filter((r) => git.isDirty(worktreePath(ws, r)));

  if (dirty.length) fail(`${ws} has uncommitted changes in: ${dirty.join(", ")} (use --force to discard)`);

  // squash-merged PRs leave no remote branch, so noUnsavedWork compares with the PR head instead of `--remotes`;
  // a stale top cache hides that merge, so read it again before refusing, as finishRemoval does
  if (!noUnsavedWork(ws)) refreshTop(ws);

  if (!noUnsavedWork(ws)) fail(`${ws} has unpushed or unmerged commits (use --force to discard)`);
}

/** Runs each repo's pre-remove hooks; a failure stops the removal unless `force`. */
function runPreRemoveHooks(ws: string, w: WorkspaceState, force: boolean) {
  for (const [repo, claim] of Object.entries(w.repos)) {
    const hookCtx: HookContext = { ws, repo };

    if (claim.branch) hookCtx.branch = claim.branch;

    if (claim.pr) hookCtx.pr = claim.pr;
    const { ok, detail } = runHooksReport("pre-remove", hookCtx);

    if (!ok && !force) fail(`a pre-remove hook for ${ws}/${repo} failed; nothing was removed (use --force to remove anyway): ${detail}`);
  }
}

export function removeWorkspace(ws: string, force: boolean) {
  if (isOrchestrationTab(ws)) {
    fail(orchestrationRemoveMessage(ws));
  }

  const state = readState();

  if (isOrphan(ws, state)) {
    return removeOrphan(ws, force);
  }

  const w = getWorkspace(state, ws);

  if (!force) refuseUnsavedWork(ws, w);
  runPreRemoveHooks(ws, w, force);

  stopWorkspaceAgent(ws);
  const stopped = stopLeftoverProcs(ws) ? "its tab, agent and processes" : "its tab and agent";
  const removed: string[] = [];

  for (const r of Object.keys(w.repos)) {
    try {
      git.removeWorktree(getRepo(r), worktreePath(ws, r), force);
    } catch (e) {
      const cause = `removing the ${r} worktree failed: ${errorMessage(e)}`;
      fail(
        removed.length
          ? `${ws} is partly removed (the ${removed.join(", ")} worktrees are gone, ${stopped} stopped); ${cause}`
          : `${ws}: ${cause}; no files were removed, but ${stopped} were stopped (reopen it with: overbridge tab ${ws})`,
      );
    }

    removed.push(r);
  }

  for (const repo of Object.keys(w.repos)) untrustFolder(worktreePath(ws, repo)); // the agent may have started in one
  removeFolder(ws);
  withState((s) => {
    delete s.workspaces[ws];
  });
  log(`removed ${ws}`);
}

/**
 * Close `ws`'s tab and stop its agent once every check before a removal has passed, before its worktrees go.
 * Never touches the caller: not its own tab, and not a supervisor or agent it runs under. A launcher file left by a
 * crash can name a reused pid, so only a process carrying this workspace's `OVERBRIDGE_NAME` is signalled.
 */
function stopWorkspaceAgent(ws: string) {
  const mux = defaultMux();

  if (process.env.OVERBRIDGE_NAME !== ws && mux.inSession() && mux.tabs().includes(ws)) mux.closeTab(ws);
  const mine = new Set((listEnvProcs("OVERBRIDGE_NAME") ?? []).filter((p) => p.env === ws).map((p) => p.pid));
  const self = new Set(ancestry(process.pid, (pid) => readProc(pid)?.ppid));
  stopLauncherProcs(ws, (pid) => pidAlive(pid) && mine.has(pid) && !self.has(pid), (pid) => process.kill(pid, "SIGTERM"));
}

/**
 * Stop what still runs as `ws` (apps, dev servers, daemons), so nothing writes into the folder once it is deleted.
 * Returns false when the process list could not be read.
 */
function stopLeftoverProcs(ws: string): boolean {
  const pids = stopWorkspaceProcs(ws);

  if (!pids) {
    log(`warning: could not list processes (ps failed or timed out), so processes of ${ws} still running were not stopped; the server's reap pass stops them later`);

    return false;
  }

  if (pids.length) {
    log(`stopped ${pids.length} process${pids.length === 1 ? "" : "es"} of ${ws} (${pids.join(", ")})`);
  }

  return true;
}

/** Delete `ws`'s folder and its per-workspace files outside it: top cache, PR views, agent state, phase, progress facts, sidebar pane, tab layout. */
function removeFolder(ws: string) {
  untrustFolder(wsDir(ws));

  const w = readState().workspaces[ws];

  // an orphan has no state to say which agent it ran; agy's settings file is optional and a fault in it must not stop the removal
  if (!w || agentOf(w) === AgentKind.Agy) {
    try {
      agyUntrust(wsDir(ws));
    } catch (e) {
      log(`warning: could not drop ${wsDir(ws)} from agy's trusted folders: ${errorMessage(e)}`);
    }
  }

  rmSync(wsDir(ws), { recursive: true, force: true });

  try {
    // scratch trees are registered in the shared clones: unregister them before their folder goes
    const stuck = dropScratchTrees(ws);

    if (stuck.length) log(`warning: could not unregister ${stuck.join(", ")} from the shared clone; run git worktree prune there`);
  } catch (e) {
    log(`warning: could not remove ${ws}'s scratch trees: ${errorMessage(e)}`);
  }

  clearSubagents(metaDir(), ws);
  [join("top", `${ws}.json`), join("agent", `${ws}.json`), join("agent", `${ws}.launcher.json`), join("agent", `${ws}.relaunch.json`), join("agent", `${ws}.shell`), join("agent", `${ws}.zero-comments`), join("agent", `${ws}.zero-comments.seen.json`), join("agent", `${ws}.turn.json`), join("context", `${ws}.json`), join("phase", `${ws}.json`), join("progress", `${ws}.json`), join("progress", `${ws}.stage.json`), join("sidebars", ws), join("workspaces", `${ws}.settings.json`), join("pr-view", ws), join("tmp", ws), join("artifacts", ws), join("propose", `${ws}.json`)].forEach((f) =>
    rmSync(join(metaDir(), f), { recursive: true, force: true }),
  );
}

/**
 * Remove an orphan: a workspace folder state does not list (`isOrphan`). Its registered worktrees are removed from
 * their bare repos and pruned, then the folder goes. Without `force` it refuses when a worktree holds uncommitted
 * changes or commits on no remote branch, or the folder holds files that are neither a worktree nor generated.
 */
function removeOrphan(name: string, force: boolean) {
  const worktrees = worktreesIn(name);

  if (!force) {
    const unsaved = worktrees.filter((w) => git.isDirty(w.path) || git.hasUnpushed(w.path)).map((w) => w.repo);

    if (unsaved.length) {
      fail(`orphan ${name} has uncommitted changes or unpushed commits in: ${unsaved.join(", ")}; nothing was removed (use --force to discard)`);
    }

    const stray = strayFiles(wsDir(name), worktrees.map((w) => basename(w.path)));

    if (stray.length) {
      fail(`orphan ${name} holds files outside its worktrees: ${stray.join(", ")}; nothing was removed (move them, or use --force to discard)`);
    }
  }

  stopLeftoverProcs(name);
  worktrees.forEach((w) => {
    git.removeWorktree(getRepo(w.repo), w.path, force);
    untrustFolder(w.path);
  });
  removeFolder(name);
  log(`removed orphan ${name}${worktrees.length ? ` (worktrees: ${worktrees.map((w) => w.repo).join(", ")})` : ""}`);
}

interface CheckoutTarget {
  branch: string;
  pr: number | undefined;
  prUrl: string | undefined;
  base: string;
  remote: Stack | undefined;
}

/** The branch, PR and base `ref` names in `wt`: a PR selector is looked up on GitHub, anything else must be a valid branch name. */
function resolveTarget(ref: string, wt: string, defaultBase: string): CheckoutTarget {
  const target: CheckoutTarget = { branch: ref, pr: undefined, prUrl: undefined, base: defaultBase, remote: undefined };
  const selector = git.parsePrRef(ref);

  if (!selector) {
    git.validateBranch(ref);

    return target;
  }

  const info = git.prInfo(wt, selector);
  const pr = info.number;
  target.pr = pr;
  target.prUrl = info.url;
  target.branch = info.headRefName;

  if (info.isCrossRepository) {
    // Fork PR: track the PR head under a local pr-N branch.
    target.branch = `pr-${pr}`;
    target.base = `refs/remotes/origin/pr/${pr}`;
    must(["git", "-C", wt, "fetch", "--quiet", "origin", `+pull/${pr}/head:${target.base}`]);

    return target;
  }

  target.remote = remoteStack(wt, pr);

  if (target.remote && !hasGhStack()) {
    log(`PR #${pr} is part of stack #${target.remote.number}; install gh-stack to pull every layer`);
    target.remote = undefined;
  }

  return target;
}

/** Claims the target for `ws` and switches the worktree to it, in one state change so a rival claim is seen. */
function claimTarget(ws: string, repo: string, target: CheckoutTarget) {
  const { branch, pr, prUrl, base, remote } = target;
  const wt = worktreePath(ws, repo);

  withState((s) => {
    // read under the lock, so a stack another checkout records inside its lock is seen here
    const stacks = localStacks(repo);
    const want = cover(stacks, [branch, ...(remote?.layers.map((l) => l.branch) ?? [])], [pr]);
    const owner = claimOwner(s, repo, want, holdings(repo, stacks), ws);

    if (owner) fail(`${repo} ${pr ? `PR #${pr} (${branch})` : branch} (or its stack or issue) is claimed by workspace ${owner}${holderNote(s, owner)}`);

    // A URL, because gh stack reads a bare number as a stack number first.
    if (remote) must(["gh", "stack", "checkout", prUrl!], { cwd: wt });
    else git.switchTo(wt, branch, base);
    const claimed: Claim = { branch, pr: pr ?? git.prForBranch(wt, branch) };

    getWorkspace(s, ws).repos[repo] = claimed;
    delete getWorkspace(s, ws).cleanup;
    delete getWorkspace(s, ws).localReview;
  });
}

/**
 * `overbridge checkout <repo> <branch|#pr>`: claim `ref` for the workspace and switch its worktree to it. A branch that exists
 * neither locally nor on origin is created from the remote default branch.
 */
export function checkout(args: string[], wsOpt?: string) {
  const ws = requireWs(wsOpt);
  let [repo, ref] = args;
  const owned = Object.keys(getWorkspace(readState(), ws).repos);

  if (repo && ref === undefined) {
    if (owned.length !== 1) fail("usage: overbridge checkout <repo> <branch|#pr>");
    [repo, ref] = [owned[0], repo];
  }

  if (!repo || !ref) fail("usage: overbridge checkout <repo> <branch|#pr>");

  if (!owned.includes(repo)) addRepo(repo, ws);

  const spec = getRepo(repo);
  const wt = worktreePath(ws, repo);
  git.fetchOnce(spec);

  const target = resolveTarget(ref, wt, `origin/${git.defaultBranch(spec)}`);
  claimTarget(ws, repo, target);
  const { branch, pr } = target;
  const stack = stackOf(displayStacks(repo), branch);
  log(`${ws}/${repo} → ${branch}${pr ? ` (PR #${pr})` : ""}${stack ? `\nstack: ${chain(stack)}` : ""}`);
  const claim = getWorkspace(readState(), ws).repos[repo];
  const hookCtx: HookContext = { ws, repo, branch };

  if (claim?.pr) hookCtx.pr = claim.pr;
  runHooks("post-checkout", hookCtx);
}

/** Root config's `agent-launch` for the workspace's agent kind, then the workspace's own (set by `relaunch`). */
export const agentLaunchOf = (w: WorkspaceState, layers = loadRootLayers()): AgentLaunch => layerLaunch(layers.agentLaunch[agentOf(w)], w.launch);

/** `overbridge shell <repo> -- <cmd>`: run `cmd` in the repo's dev shell, or as it is when the repo has none. */
/** `cmd` in `repo`'s dev shell, run from the cwd when it is inside the worktree, else from the worktree. */
/** `argvFor` can rewrite the command from the repo's config, the directory it runs in, and the worktree. */
function inRepoShell(ws: string, repo: string, cmd: string[], argvFor = (_config: ProjectConfig, _cwd: string, _dir: string) => cmd) {
  if (!getWorkspace(readState(), ws).repos[repo]) fail(`${repo} is not in ${ws}`);
  const dir = worktreePath(ws, repo);
  const here = process.cwd();
  const config = loadRepoConfig(dir, repo);
  const cwd = isInside(here, dir) ? here : dir;

  return { config, inv: shellInvocation(repo, dir, config.shell, argvFor(config, cwd, dir), { cwd }) };
}

export function shell(repo: string, cmd: string[], wsOpt?: string) {
  const ws = requireWs(wsOpt);

  if (!cmd.length) fail("usage: overbridge shell <repo> [--ws name] -- <cmd>...");
  const { inv } = inRepoShell(ws, repo, cmd);
  process.exit(exec(inv.cmd, { cwd: inv.cwd, env: inv.env }));
}

export function enterDir(wsOpt: string | undefined, repoArg: string | undefined, dir: string): void {
  const ws = requireWs(wsOpt);
  const repos = Object.keys(getWorkspace(readState(), ws).repos);

  if (repoArg !== undefined && !repos.includes(repoArg)) {
    fail(`${repoArg} is not in ${ws}`);
  }

  const repo = repoArg ?? repos.find((r) => isInside(process.cwd(), worktreePath(ws, r))) ?? (repos.length === 1 ? repos[0] : undefined);
  const target = resolve(repo ? worktreePath(ws, repo) : process.cwd(), dir);
  const owner = repos.find((r) => isInside(target, worktreePath(ws, r)));

  if (!owner || (repo !== undefined && owner !== repo)) {
    fail(`--dir ${dir} resolves to ${target}, outside ${repo ?? "every repo of " + ws}: give a folder inside the repo, relative to its worktree (--dir libs/ui)`);
  }

  if (!existsSync(target) || !statSync(target).isDirectory()) {
    fail(`--dir ${dir}: no folder at ${target}; give a folder relative to the repo's worktree (--dir libs/ui)`);
  }

  process.chdir(target);
}
