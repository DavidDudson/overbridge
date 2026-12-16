import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { chainRefusal, withLocalBin } from "./check-command";
import { runnerRefusal } from "./runner-ban";
import { getRepo } from "./config";
import { markLive, markText, parseItems, readHeadSha } from "./cleanup-mark";
import * as git from "./git";
import type { PrChecksTarget } from "./pr-checks";
import { slugOfDir } from "./repo-slug";
import { CheckScopeMode, checkClassNames, configPath, getConfigValue, loadConfigFile, loadRepoConfig, loadRootLayers, parseYaml, type ProjectConfig, rootConfigPath, setsRootOnlyTimeout } from "./project-config";
import type { Bindings } from "./binding-types";
import { bindingConflicts } from "./bindings";
import { aheadRows } from "./ahead";
import { noUnsavedWork, refreshTop } from "./top";
import { clearPhase, parseLayer, PHASES, writePhase } from "./task-status";
import { historyStore, redactCommand } from "./history";
import { runAssertions } from "./assertion-run";
import { checkChanged, DEFAULT_TARGETS, StepKind, type StepResult } from "./check-changed";
import { CheckResult, checkKey, clearLocalFacts, recordCheckOutcome } from "./progress-facts";
import { agentDirOf, canResume, chooseLayout, tmuxInclude } from "./layout";
import { isOrchestrationTab, orchestrationRemoveMessage, ROOT_TAB, type OrchestrationTab } from "./orchestration";
import { isOrphan, strayFiles, worktreesIn } from "./orphan";
import { restartAfter, STOP_SIGNALS } from "./orchestration-keep";
import { clearSubagents, sessionEndedForGood } from "./agent-state";
import { afterAgentExit, launchArgs } from "./agent-restart";
import { runHosted } from "./session-host";
import { CaptureBuffer, hasView, renderOutput, type OutputView } from "./check-output";
import { failedOn, failureKind, failureMarker, readFailures, recordFailure, replayableFailure, replayLine, ReplayScope, TailBuffer, passedOn, readPasses, recordPass, READS_A_REF, refStamp, resolveRef, shouldRecord, worktreeInputsStamp } from "./check-pass";
import { worktreeTree } from "./turn-snapshot";
import { clearBatch, openProposals } from "./change-proposal-store";
import { proposalsText } from "./change-proposal";
import { currentWorkspace, ensureWsTmp, isInside, metaDir, NAME_RE, ORCHESTRATION_ENV, repoOf, root, scratchEnv, selfCommand, sessionName, worktreePath, wsDir } from "./paths";
import { type HookContext, runHooks, runHooksReport } from "./hooks";
import { mcpConfig, orchestratorLaunchPrompt, orchestratorPrompt, scaffold, scaffoldOrchestration, scaffoldPlugins, workspaceSettingsPath } from "./scaffold";
import { defaultMux, layoutPath, type Mux, tmuxConfPath } from "./mux";
import { requireTab, TabFocus } from "./tab";
import { adminPrompt, isAdmin } from "./admin";
import { agentWaitSeconds, CheckExit, runCheck, timeoutRefusal } from "./check-queue";
import { AGENT_JOIN_SECONDS, awaitHolder, detachedMessage, HOLD_ENV, parseHold } from "./check-hold";
import { newBatchId, recordWakeResult, registerWake } from "./check-wake-store";
import { WAKE_TAIL_LINES, wakeMessage, wakeOutcomeOf } from "./check-wake";
import { liveHolder, spawnHolder } from "./check-hold-run";
import { estimateFor, readEstimates } from "./check-estimate";
import { timeoutFor, TimeoutSource } from "./check-timeout";
import { graphBuild, readGraphFile, removeGraphFile } from "./graph-build";
import { isHeavy } from "./heavy";
import { refusalMessage, scopeRefusal } from "./check-scope";
import { type ClaimContext, workspaceClass } from "./workspace-class";
import { worklistFacts } from "./worklist-class";
import { trustFolder, untrustFolder } from "./claude-trust";
import { shellInvocation } from "./shell";
import { chain, cover, displayStacks, hasGhStack, localStacks, remoteStack, type Stack, stackOf } from "./stack";
import { sameHeads } from "./cleanup-mark";
import { awaitsLocalReview, hasPr, parseRisk, type RiskRequest, summaryProblem } from "./local-review";
import { agentOf, type CleanupMark, iceboxLabel, IceboxReason, iceboxReason, type Claim, claimOwner, holderNote, type ReboundFrom, getWorkspace, isIceboxed, isRemoving, readState, withState, type WorkspaceState } from "./state";
import { AgentKind } from "./agent-kind";
import { agyArgs, agyTrust, agyUntrust } from "./agy";
import { errorMessage, exec, fail, isRecord, isString, log, must, naturalSort, run, shellQuote, spawnCwd } from "./util";
import { type AgentLaunch, CODE_MODE_ENV, codeModeDefault, layerLaunch } from "./agent-launch";
import { clearLauncher, ancestry, descendants, stopLauncherProcs, RELAUNCH_SIGNAL, relaunchExtra, takeRelaunchRequest, writeLauncher } from "./agent-supervisor";
import { listEnvProcs, listProcs, pidAlive, pidsAlive, readProc } from "./proc";
import { constants } from "node:os";
import { reapForUp, stopWorkspaceProcs } from "./reap";
import { dropScratchTrees } from "./scratch-tree";
import { agentGitEnv, preCommitReplacement } from "./git-hook";
import { type PreCommitConfig, withBase } from "./pre-commit";
import { branchBase } from "./branch-base";
import { splitCommand } from "./split-command";
import type { Subprocess } from "bun";

/** What a workspace really holds in `repo`: its claim, its worktree head, and the stacks of either. */
export const holdings = (repo: string, stacks: Stack[]) => (ws: string, c: Claim) =>
  cover(stacks, [c.branch, git.currentBranch(worktreePath(ws, repo))], [c.pr]);

export function requireWs(explicit?: string): string {
  const ws = explicit ?? currentWorkspace();

  if (!ws) fail("not inside a workspace; cd into one or pass --ws <name>");
  getWorkspace(readState(), ws);

  return ws;
}

export function newWorkspace(name: string | undefined, repos: string[], mux?: Mux, agent?: AgentKind) {
  if (!name) fail("usage: overbridge new <name> [-r repo]... [--agent claude|agy] (name it for its work item, e.g. ENG-123 or gh-app-12)");
  createWorkspace(name, repos, agent);
  requireTab(name, undefined, TabFocus.Background, mux);
  console.log(name);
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

export function addRepo(repo: string, wsOpt?: string) {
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

/**
 * `overbridge checkout <repo> <branch|#pr>`: claim `ref` for the workspace and switch its worktree to it.
 * A branch that exists neither locally nor on origin is created from `opts.base` (default: the remote default
 * branch); `start` passes `HEAD` to carry a task branch's work onto the item's branch, and `reboundFrom` to record
 * what the claim moved from (a plain checkout leaves no lineage).
 */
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
function claimTarget(ws: string, repo: string, target: CheckoutTarget, reboundFrom: ReboundFrom | undefined) {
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

    if (reboundFrom) claimed.reboundFrom = reboundFrom;
    getWorkspace(s, ws).repos[repo] = claimed;
    delete getWorkspace(s, ws).cleanup;
    delete getWorkspace(s, ws).localReview;
  });
}

export function checkout(args: string[], wsOpt?: string, opts: { base?: string; reboundFrom?: ReboundFrom } = {}) {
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

  const target = resolveTarget(ref, wt, opts.base ?? `origin/${git.defaultBranch(spec)}`);
  claimTarget(ws, repo, target, opts.reboundFrom);
  const { branch, pr } = target;
  const stack = stackOf(displayStacks(repo), branch);
  log(`${ws}/${repo} → ${branch}${pr ? ` (PR #${pr})` : ""}${stack ? `\nstack: ${chain(stack)}` : ""}`);
  const claim = getWorkspace(readState(), ws).repos[repo];
  const hookCtx: HookContext = { ws, repo, branch };

  if (claim?.pr) hookCtx.pr = claim.pr;
  runHooks("post-checkout", hookCtx);
}

/** What `release --cleanup` and `cleanup mark` record: why the workspace can go and the follow-up items it filed. */
export interface CleanupRequest {
  reason?: string | undefined;
  /** Comma-separated item ids. */
  items?: string | undefined;
}

function headsOf(w: WorkspaceState, ws: string): CleanupMark["heads"] {
  const heads: CleanupMark["heads"] = {};

  for (const r of Object.keys(w.repos)) {
    const sha = git.headSha(worktreePath(ws, r));

    if (sha) heads[r] = sha;
  }

  if (!Object.keys(heads).length) fail(`${ws} has no readable worktree to mark`);

  return heads;
}

/** Record the agent's cleanup mark on `w`: each repo's HEAD now, so a later commit, push or PR makes it stale. */
function setMark(w: WorkspaceState, ws: string, request: CleanupRequest) {
  const reason = request.reason?.trim();

  if (!reason) fail("a cleanup mark needs --reason \"<why this workspace can go>\"");

  const heads = headsOf(w, ws);
  const items = parseItems(request.items);
  w.cleanup = { reason, at: new Date().toISOString(), heads };

  if (items.length) w.cleanup.items = items;
}

/** `overbridge cleanup mark --reason <why> [--items a,b]`: this workspace's agent says it is done with nothing to ship. */
export function cleanupMark(request: CleanupRequest, wsOpt?: string) {
  const ws = requireWs(wsOpt);
  withState((s) => setMark(getWorkspace(s, ws), ws, request));
  log(`${ws} marked ready for cleanup; it goes once it holds nothing unsaved (a commit, push or PR clears the mark)`);
}

export function localReviewReady(summary: string | undefined, wsOpt?: string) {
  const problem = summaryProblem(summary);

  if (problem) fail(problem);

  const ws = requireWs(wsOpt);
  const current = getWorkspace(readState(), ws);
  const dirty = Object.keys(current.repos).filter((r) => git.isDirty(worktreePath(ws, r)));

  if (dirty.length) fail(`${ws} has uncommitted changes in ${dirty.join(", ")}; commit them, then mark the work for local review`);

  if (hasPr(current)) fail(`${ws} already has a PR: local review is for work not yet shipped; push to the PR instead`);

  withState((s) => {
    const w = getWorkspace(s, ws);
    const heads = headsOf(w, ws);
    const kept = w.localReview?.risks?.length && sameHeads(w.localReview.heads, heads) ? { risks: w.localReview.risks } : {};
    w.localReview = { summary: summary!.trim(), at: new Date().toISOString(), heads, ...kept };
  });
  log(`${ws} is awaiting local review; mark its riskiest chunks with local_review_risk, then end your turn. The user reviews it from the sidebar, a commit or PR clears the mark`);
}

export function localReviewRisk(request: RiskRequest, wsOpt?: string, live: (ws: string, w: WorkspaceState) => boolean = awaitsLocalReview) {
  const ws = requireWs(wsOpt);

  const added = withState((s) => {
    const w = getWorkspace(s, ws);

    if (!w.localReview || !live(ws, w)) {
      fail(`${ws} is not awaiting local review (no mark, or a commit or PR cleared it): mark the work with local-review ready first, then mark its risky chunks`);
    }

    const parsed = parseRisk(request, Object.keys(w.repos), w.localReview.risks?.length ?? 0);

    if (!parsed.ok) {
      fail(parsed.error);
    }

    w.localReview = { ...w.localReview, risks: [...(w.localReview.risks ?? []), parsed.risk] };

    return parsed.risk;
  });

  log(`${ws}: marked ${added.repo}/${added.file}${added.lines ? `:${added.lines.join("-")}` : ""} as risky for the local review`);
}

export function localReviewClear(wsOpt?: string) {
  const ws = requireWs(wsOpt);
  withState((s) => {
    const w = getWorkspace(s, ws);
    delete w.localReview;

    if (w.iceboxed && iceboxReason(w.iceboxed) === IceboxReason.LocalReview) {
      w.iceboxed = { ...w.iceboxed, reason: IceboxReason.Frozen };
    }
  });
  log(`${ws} is no longer awaiting local review`);
}

/** `overbridge cleanup unmark`: take the mark back. */
export function cleanupUnmark(wsOpt?: string) {
  const ws = requireWs(wsOpt);
  withState((s) => {
    delete getWorkspace(s, ws).cleanup;
  });
  log(`${ws} is no longer marked for cleanup`);
}

export function release(repo: string | undefined, wsOpt?: string, cleanup?: CleanupRequest) {
  const ws = requireWs(wsOpt);

  if (cleanup && !cleanup.reason?.trim()) fail("release --cleanup needs --reason \"<why this workspace can go>\"");

  withState((s) => {
    const w = getWorkspace(s, ws);
    const repos = repo ? [repo] : Object.keys(w.repos);

    for (const r of repos) {
      if (!w.repos[r]) fail(`${r} is not in ${ws}`);
      // Detach in place: keeps files untouched, frees the branch for other worktrees.
      run(["git", "-C", worktreePath(ws, r), "switch", "--quiet", "--detach"]);
      w.repos[r] = {};
      log(`released ${ws}/${r}`);
    }

    if (cleanup) {
      setMark(w, ws, cleanup);
      log(`${ws} marked ready for cleanup`);
    }
  });
}

/**
 * What `overbridge pr checks` reads: `repo`'s claimed PR in the workspace (the only claimed repo when none is named), or
 * `prOpt`. The local HEAD is compared only when the PR is the claim's own.
 */
export function prChecksTarget(repo: string | undefined, prOpt: string | undefined, wsOpt?: string): PrChecksTarget {
  const ws = requireWs(wsOpt);
  const claims = Object.entries(getWorkspace(readState(), ws).repos);
  const candidates = prOpt === undefined ? claims.filter(([, c]) => c.pr !== undefined) : claims;
  const named = repo === undefined ? candidates : claims.filter(([r]) => r === repo);

  if (named.length !== 1) {
    fail(repo === undefined ? `${ws} has ${named.length} candidate repos; name one: overbridge pr checks <repo>` : `${repo} is not in ${ws}`);
  }

  const [name, claim] = named[0]!;
  const pr = prOpt === undefined ? claim.pr : Number(prOpt);

  if (pr === undefined || !Number.isInteger(pr) || pr <= 0) {
    fail(prOpt === undefined ? `${ws}/${name} has no PR recorded; run overbridge pr ${name}, or pass --pr <number>` : `--pr takes a PR number, not '${prOpt}'`);
  }

  const dir = worktreePath(ws, name);
  const slug = slugOfDir(dir) ?? fail(`${name}'s origin is not a GitHub repo`);
  const target: PrChecksTarget = { slug, pr, dir };
  // on a stack HEAD can sit on another layer until `overbridge pr` moves the claim, so HEAD counts only on the claimed branch
  const head = pr === claim.pr && claim.branch !== undefined && git.currentBranch(dir) === claim.branch ? git.headSha(dir) : undefined;

  if (head) target.head = head;

  return target;
}

/** The GitHub slug for a run id with no PR: the repo named, else this directory's, else the workspace's only repo. */
export function slugForRun(repo: string | undefined, wsOpt?: string): string {
  const ws = requireWs(wsOpt);
  const names = Object.keys(getWorkspace(readState(), ws).repos);
  const name = repo ?? (names.length === 1 ? names[0] : undefined);

  if (name !== undefined && !names.includes(name)) fail(`${name} is not in ${ws}`);

  const dir = name === undefined ? process.cwd() : worktreePath(ws, name);

  return slugOfDir(dir) ?? fail(name === undefined ? "name a repo: overbridge ci logs <repo> --run <id>" : `${name}'s origin is not a GitHub repo`);
}

export function recordPr(repo: string | undefined, wsOpt?: string) {
  const ws = requireWs(wsOpt);
  // hooks run after the lock is released, so a hook may call overbridge itself
  const found: { repo: string; branch: string; pr: number }[] = [];
  withState((s) => {
    const w = getWorkspace(s, ws);

    for (const r of repo ? [repo] : Object.keys(w.repos)) {
      const c = w.repos[r] ?? fail(`${r} is not in ${ws}`);
      // gh stack up/down/init/add move HEAD between layers; the claim follows it within a stack.
      const stacks = localStacks(r);
      const head = git.currentBranch(worktreePath(ws, r));
      const stack = stackOf(stacks, head);

      if (head && stack && head !== c.branch && (!c.branch || stackOf([stack], c.branch))) {
        const owner = claimOwner(s, r, cover(stacks, [head]), holdings(r, stacks), ws);

        if (owner) fail(`${r} stack ${chain(stack)} overlaps a claim by workspace ${owner}`);
        c.branch = head;
      }

      if (!c.branch) continue;
      c.pr = git.prForBranch(worktreePath(ws, r), c.branch);
      log(`${ws}/${r} ${c.branch}: ${c.pr ? `PR #${c.pr}` : "no PR"}`);

      if (c.pr) {
        found.push({ repo: r, branch: c.branch, pr: c.pr });
        delete w.cleanup;
        delete w.localReview;
      }
    }
  });

  for (const f of found) runHooks("post-pr", { ws, ...f });
}

type StatusRow = {
  ws: string;
  agent: AgentKind;
  repo: string;
  branch: string;
  pr: number | undefined;
  head: string;
  dirty: boolean;
  /** `git status --porcelain` lines of a dirty worktree (at most `git.CHANGED_MAX`), so no second `git status` is needed; unset when clean. */
  changed?: string[];
  iceboxed: boolean;
  /** Why it is iceboxed (`frozen`, `blocked on …`, `paused`); unset when it is not. */
  reason: string | undefined;
  stack: Stack | undefined;
  reboundFrom: ReboundFrom | undefined;
  /** The agent's live cleanup recommendation, with its follow-up items. */
  cleanup: string | undefined;
  /** Being removed: it has no tab, and its claims go once the removal ends. */
  removing: boolean;
  proposals: number;
};

export function status(all: boolean, json: boolean) {
  const s = readState();
  const cur = currentWorkspace();
  const names = (all || !cur ? Object.keys(s.workspaces) : [cur]).sort(naturalSort);

  const rows = names.flatMap((ws): StatusRow[] => {
    const repos = Object.entries(getWorkspace(s, ws).repos);
    const iceboxed = isIceboxed(getWorkspace(s, ws));
    const record = getWorkspace(s, ws).iceboxed;
    const reason = record ? iceboxLabel(record) : undefined;
    const agent = agentOf(getWorkspace(s, ws));
    const mark = getWorkspace(s, ws).cleanup;
    const live = markLive(mark, Object.fromEntries(repos.map(([repo, c]) => [repo, { sha: readHeadSha(worktreePath(ws, repo)), pr: c.pr !== undefined }])));
    const cleanup = live && mark ? markText(mark) : undefined;
    const removing = isRemoving(getWorkspace(s, ws));
    const proposals = openProposals(metaDir(), ws);

    if (!repos.length)
      return [{ ws, agent, repo: "", branch: "", pr: undefined, head: "", dirty: false, iceboxed, reason, stack: undefined, reboundFrom: undefined, cleanup, removing, proposals }];

    return repos.map(([repo, c]) => {
      const wt = worktreePath(ws, repo);
      const head = git.head(wt);
      const stacks = displayStacks(repo);
      const stack = stackOf(stacks, head) ?? stackOf(stacks, c.branch);

      const changed = git.changedFiles(wt);

      const row: StatusRow = { ws, agent, repo, branch: c.branch ?? "", pr: c.pr, head, dirty: changed.length > 0, iceboxed, reason, stack, reboundFrom: c.reboundFrom, cleanup, removing, proposals };

      if (changed.length) row.changed = changed;

      return row;
    });
  });

  if (json) return console.log(JSON.stringify(rows, null, 2));

  const stackCell = (r: (typeof rows)[number]) => {
    if (!r.stack) return "";
    const at = r.stack.layers.findIndex((l) => l.branch === r.head);
    const prs = r.stack.layers.map((l) => (l.pr ? `#${l.pr}` : "-")).join(" ");

    return `${r.stack.number ? `#${r.stack.number}` : "local"} ${at < 0 ? "-" : at + 1}/${r.stack.layers.length} (${prs})`;
  };

  table(
    ["ws", "repo", "claim", "pr", "head", "stack", ""],
    rows.map((r) => [
      r.ws === cur ? `${r.ws}*` : r.ws,
      r.repo,
      r.branch || (r.repo ? "-" : ""),
      r.pr ? `#${r.pr}` : "",
      r.head === r.branch ? "" : r.head,
      stackCell(r),
      [r.agent === AgentKind.Claude ? "" : r.agent, r.removing ? "removing" : "", r.reason ?? "", r.cleanup ? `ready for cleanup: ${r.cleanup}` : "", r.proposals ? `${proposalsText(r.proposals)} waiting` : "", r.dirty ? "dirty" : "", r.reboundFrom ? `from ${r.reboundFrom.branch}${r.reboundFrom.pr ? ` #${r.reboundFrom.pr}` : ""}` : ""].filter(Boolean).join(" "),
    ]),
  );
}

/** The workspaces that get a tab: every one but the iceboxed (`thaw` reopens those). */
function workspaceNames(): string[] {
  const all = readState().workspaces;
  const names = Object.keys(all).sort(naturalSort);

  if (!names.length) fail("no workspaces yet; create one with `overbridge new`");

  return names.filter((ws) => !isIceboxed(all[ws]));
}

/** Print the layout `up` would use: the generated tmux script. */
export function layout() {
  log("layout: generated tmux script");
  process.stdout.write(chooseLayout(workspaceNames(), selfCommand()).text);
}

export function up(fresh: boolean, mux: Mux = defaultMux()) {
  if (mux.inSession()) fail(`already inside tmux; detach first, or open one workspace's tab with \`overbridge up <name>\``);
  const names = workspaceNames();
  names.forEach(scaffold);
  const session = sessionName();
  // a root config that does not load stops `up` here with its own error, as `reapForUp` would just after
  const choice = chooseLayout(names, selfCommand(), session, tmuxInclude(loadRootLayers().tmuxConf));
  const file = layoutPath();
  writeFileSync(file, choice.text);
  writeFileSync(tmuxConfPath(), choice.conf);
  // processes of workspaces that are gone keep running unseen
  reapForUp();
  let exists = mux.sessionExists(session);

  if (exists && fresh) {
    mux.killSession(session);
    exists = false;
  }

  if (exists) log(`attaching to ${session} (use \`overbridge up --fresh\` to rebuild the layout)`);
  recordLaunch(session, exists ? "attach" : fresh ? "fresh" : "create");
  process.exit(exec(exists ? mux.attachCommand(session) : mux.createCommand(session, file)));
}

/**
 * One line per launch in `launch.log`, so a session that vanished and came back shows when it was relaunched and by
 * what. A failed write must never stop the launch.
 */
function recordLaunch(session: string, action: "attach" | "create" | "fresh") {
  try {
    appendFileSync(join(metaDir(), "launch.log"), `${new Date().toISOString()} tmux ${session} ${action} pid=${process.pid} ppid=${process.ppid}\n`);
  } catch {
    // diagnostics only
  }
}

/** A workspace Claude's argv: `--name <ws>` names the session after its workspace so `ListAgents` and `SendMessage` reach it by that name. */
export const workspaceClaudeArgs = (ws: string, settings: string, extra: readonly string[]) => ["claude", "--settings", settings, "--mcp-config", mcpConfig(), "--name", ws, ...extra];

/**
 * Launch the agent in `agentDir` (the repo folder, so its `overbridge.yml` is found; see `layout.ts`). With
 * exactly one repo that declares a dev shell it starts inside it; with several it starts plain and the workspace
 * CLAUDE.md points it at `overbridge shell`. Started in a repo folder it loads the workspace settings through
 * `--settings`, because Claude reads `.claude/settings.json` only from its own folder (CLAUDE.md it finds upward).
 */
export async function claude(ws: string, extra: string[]): Promise<never> {
  if (process.env[NO_SUPERVISOR_ENV]) {
    const inv = agentInvocation(ws, launchArgs(extra, canResume(ws), extra));
    process.exit(exec(inv.cmd, { cwd: inv.cwd, env: inv.env }));
  }

  // obd hosts the session when it can: the agent then outlives this pane and obd supervises it (crates/obd/src/session_run.rs)
  const hosted = await runHosted({ ws, meta: metaDir(), invoke: (args) => agentInvocation(ws, args), extra: launchArgs(extra, canResume(ws), extra) });

  if (hosted !== undefined) process.exit(hosted);

  const agent: RunningAgent = { tree: [] };
  // Ctrl-C belongs to the agent; without a handler it would also kill this supervisor
  process.on("SIGINT", () => {});
  // one handler for the supervisor's whole life: an unhandled SIGUSR2 would end it
  process.on(RELAUNCH_SIGNAL, () => stopAgent(agent));

  for (const signal of ["SIGTERM", "SIGHUP"] as const) {
    process.on(signal, () => {
      signalTree(agent, signal);
      clearLauncher(ws, process.pid);
      process.exit(128 + constants.signals[signal]);
    });
  }

  const session = async (wanted: string[], streak: number): Promise<never> => {
    const startedMs = Date.now();
    const args = launchArgs(wanted, canResume(ws), extra);
    let ran: { code: number; signal: string | null };

    try {
      ran = await runAgent(ws, args, agent);
    } catch (e) {
      // a launch that cannot start (a folder not there yet, a dev shell failing) must not end the supervisor and
      // close the pane: that leaves a tab with no agent
      const failed = restartAfter(Date.now() - startedMs, streak);
      log(`${ws}: the agent did not start (${errorMessage(e)}); trying again in ${Math.max(failed.delayMs, SPAWN_RETRY_MS) / 1_000}s`);
      await Bun.sleep(Math.max(failed.delayMs, SPAWN_RETRY_MS));

      return session(extra, failed.streak);
    }

    const { code, signal } = ran;
    const request = takeRelaunchRequest(ws);

    if (request) {
      log(`${ws}: relaunching the agent`);

      return session(relaunchExtra(request), 0);
    }

    const next = afterAgentExit({ elapsedMs: Date.now() - startedMs, streak, endedForGood: sessionEndedForGood(ws), signal });

    if (!next.restart) {
      process.exit(code);
    }

    log(`${ws}: the agent exited (${signal ?? code}); starting it again${next.delayMs ? ` in ${next.delayMs / 1_000}s` : ""}`);

    if (next.delayMs) await Bun.sleep(next.delayMs);

    return session(next.args, next.streak);
  };

  return session(extra, 0);
}

/** How long a launch that threw (no process started) waits before the next try. */
const SPAWN_RETRY_MS = 2_000;

/** Set to run the agent the old way, as a plain child with no supervisor; `relaunch` then reopens the tab instead. */
const NO_SUPERVISOR_ENV = "OVERBRIDGE_NO_SUPERVISOR";

/** Root config's `agent-launch` for the workspace's agent kind, then the workspace's own (set by `relaunch`). */
export const agentLaunchOf = (w: WorkspaceState, layers = loadRootLayers()): AgentLaunch => layerLaunch(layers.agentLaunch[agentOf(w)], w.launch);

/** How long a relaunch waits for the agent to exit on SIGTERM before it sends SIGKILL. */
const RELAUNCH_KILL_MS = 10_000;

/** The supervisor's current agent, and the processes a relaunch signalled, which must be gone before the next start. */
interface RunningAgent {
  child?: Subprocess;
  tree: number[];
}

/**
 * Signal the agent and everything under it. With a dev-shell `enter` prefix the child is a shell wrapper, so
 * signalling only the child would leave the real agent running beside the next one.
 */
function signalTree(agent: RunningAgent, signal: NodeJS.Signals) {
  if (!agent.child) {
    return;
  }

  const tree = [agent.child.pid, ...descendants(agent.child.pid, listProcs())];
  agent.tree = [...new Set([...agent.tree, ...tree])];
  tree.forEach((pid) => {
    try {
      process.kill(pid, signal);
    } catch {
      // already gone
    }
  });
}

function stopAgent(agent: RunningAgent) {
  const target = agent.child;
  signalTree(agent, "SIGTERM");
  // the restarted agent is a new child: the timer must never reach it
  setTimeout(() => {
    if (agent.child === target) {
      signalTree(agent, "SIGKILL");
    }
  }, RELAUNCH_KILL_MS).unref();
}

/** Wait until every signalled process has exited, killing what is left after `RELAUNCH_KILL_MS`. */
async function waitTreeGone(agent: RunningAgent) {
  const deadline = Date.now() + RELAUNCH_KILL_MS;

  while (agent.tree.length && pidsAlive(agent.tree).size && Date.now() < deadline) {
    await Bun.sleep(100);
  }

  pidsAlive(agent.tree).forEach((pid) => {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      // already gone
    }
  });
  agent.tree = [];
}

/** Run the agent once, recording this supervisor and its child so `overbridge relaunch` can restart it. */
async function runAgent(ws: string, extra: string[], agent: RunningAgent): Promise<{ code: number; signal: string | null }> {
  const inv = agentInvocation(ws, extra);
  const child = Bun.spawn({ cmd: inv.cmd, cwd: spawnCwd(inv.cwd), env: { ...process.env, ...inv.env }, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
  agent.child = child;
  writeLauncher(ws, { pid: process.pid, child: child.pid });

  try {
    await child.exited;
    await waitTreeGone(agent);
  } finally {
    agent.child = undefined;
    clearLauncher(ws, process.pid);
  }

  return { code: child.exitCode ?? 1, signal: child.signalCode?.toString() ?? null };
}

/** A repo's `pre-commit` settings for `agentGitEnv`; none when its config cannot load, so its hooks run as written. */
function preCommitOf(dir: string, repo: string): { dir: string; config: PreCommitConfig }[] {
  try {
    return [{ dir, config: loadRepoConfig(dir, repo).preCommit }];
  } catch {
    return [];
  }
}

function agentInvocation(ws: string, extra: string[]) {
  const w = getWorkspace(readState(), ws);
  const launch = agentLaunchOf(w);
  const repos = Object.keys(w.repos);
  const isAgy = agentOf(w) === AgentKind.Agy;
  scaffold(ws);
  const cwd = agentDirOf(ws);
  trustFolder(wsDir(ws));

  if (isAgy) agyTrust(wsDir(ws));

  if (cwd !== wsDir(ws)) trustFolder(cwd);
  const [only] = repos;
  const spec = repos.length === 1 && only ? loadRepoConfig(worktreePath(ws, only), only).shell : undefined;
  const args = [...launch.args, ...extra, ...(isAdmin(w) && !isAgy ? ["--append-system-prompt", adminPrompt()] : [])];
  const argv = isAgy ? agyArgs(args) : workspaceClaudeArgs(ws, cwd === wsDir(ws) ? scaffoldPlugins() : workspaceSettingsPath(ws), args);
  const inv = shellInvocation(only ?? "", only ? worktreePath(ws, only) : wsDir(ws), spec, argv, { cwd });
  // Code Mode is a Claude Code setting; the launch layers and the shell's env override this default
  const agentEnv: Record<string, string> = isAgy ? {} : codeModeDefault();
  mkdirSync(dirname(agentShellFile(ws)), { recursive: true });

  if (spec && only) writeFileSync(agentShellFile(ws), only);
  else rmSync(agentShellFile(ws), { force: true });

  const env = { ...agentEnv, ...inv.env, ...launch.env };
  const gitEnv = agentGitEnv(ws, { ...process.env, ...env }, repos.flatMap((r) => preCommitOf(worktreePath(ws, r), r)));

  return { cmd: inv.cmd, cwd: inv.cwd, env: { ...env, ...gitEnv, OVERBRIDGE_NAME: ws, OVERBRIDGE_ROOT: root(), ...scratchEnv(ws) } };
}

/**
 * The orchestrator's `claude` argv: its settings (hooks and guard) and its brief appended to the system prompt.
 */
export const orchestrationArgs = (settings: string, extra: readonly string[]) => [
  "claude",
  "--settings",
  settings,
  "--mcp-config",
  mcpConfig(),
  "--append-system-prompt",
  orchestratorPrompt(),
  ...extra,
];

/** The root config's Code Mode setting for Claude, the only `agent-launch` env the orchestrator honors. */
const rootCodeMode = (): Record<string, string> => {
  const v = loadRootLayers().agentLaunch[AgentKind.Claude]?.env[CODE_MODE_ENV];

  return v === undefined ? {} : { [CODE_MODE_ENV]: v };
};

/**
 * Run an orchestration tab's Claude in its folder, with the agent-state hooks, the orchestrator guard and its
 * brief, and start a fresh session each time one ends, so the tab always has one. `extra` and the launch
 * triage apply to the first session only. Closing the tab or the session (a hang-up or terminate signal) stops the loop.
 * `OVERBRIDGE_NAME` is blanked so a value inherited from the launching shell cannot bind it to a workspace.
 */
export function claudeOrchestration(t: OrchestrationTab, extra: string[]): never {
  const env = { ...process.env, ...codeModeDefault(), ...rootCodeMode(), OVERBRIDGE_NAME: "", [ORCHESTRATION_ENV]: t.tab, OVERBRIDGE_ROOT: root() };
  // Ctrl-C belongs to Claude; without a handler it would also kill this loop
  process.on("SIGINT", () => {});

  const session = (args: string[], streak: number): never => {
    const startedMs = Date.now();
    const p = Bun.spawnSync({ cmd: orchestrationArgs(scaffoldOrchestration(t.tab), args), cwd: t.dir(), env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

    if (p.signalCode && STOP_SIGNALS.has(String(p.signalCode))) {
      process.exit(1);
    }

    const next = restartAfter(Date.now() - startedMs, streak);

    if (next.delayMs) {
      log(`${t.tab}: claude exited quickly ${next.streak} times in a row; starting a fresh session in ${next.delayMs / 1_000}s`);
      Bun.sleepSync(next.delayMs);
    } else {
      log(`${t.tab}: claude exited; starting a fresh session`);
    }

    return session([], next.streak);
  };

  return session(firstSessionArgs(t, extra), 0);
}

/** The first session's args: unless they carry a prompt (a word that is not a flag, or anything after `--`), the orchestrator triages every open PR as it opens. */
export function firstSessionArgs(t: Pick<OrchestrationTab, "tab">, extra: readonly string[]): string[] {
  const hasPrompt = extra.some((a) => a === "--" || !a.startsWith("-"));

  return t.tab === ROOT_TAB && !hasPrompt ? [...extra, "--", orchestratorLaunchPrompt()] : [...extra];
}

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

/** The repo a check runs in: the one named, else the one the cwd is in, else the workspace's only repo. */
function checkRepo(ws: string, repoArg: string | undefined): string {
  const repos = Object.keys(getWorkspace(readState(), ws).repos);
  const here = repoOf(process.cwd());

  return (
    repoArg ??
    (here && repos.includes(here) ? here : undefined) ??
    (repos.length === 1 ? repos[0] : undefined) ??
    fail(`name the repo to check in: overbridge check <repo> -- <cmd> (${ws} holds ${repos.join(", ") || "no repos"})`)
  );
}

interface WakeRun {
  batch?: string | undefined;
  detachNow?: boolean | undefined;
  onQueued?: (() => void) | undefined;
  onTail?: ((tail: string) => void) | undefined;
}

/** Everything `check` takes: the command, and the options its flags set. */
export interface CheckRequest {
  repoArg: string | undefined;
  cmd: string[];
  wsOpt?: string | undefined;
  timeoutSeconds?: number | undefined;
  force?: boolean | undefined;
  stdoutFile?: string | undefined;
  fresh?: boolean | undefined;
  view?: OutputView | undefined;
  wake?: WakeRun | undefined;
}

/**
 * `overbridge check [repo] -- <cmd>`: run `cmd` in the repo's dev shell through the shared check queue. The repo
 * defaults to the one the cwd is in, then to the workspace's only repo.
 */
export async function check(req: CheckRequest): Promise<number> {
  const hold = parseHold(process.env[HOLD_ENV]);

  if (!hold) {
    return checkOnce(req);
  }

  const ws = requireWs(req.wsOpt);
  const repo = checkRepo(ws, req.repoArg);
  const command = req.cmd.map(shellQuote).join(" ");
  const held = { repo, command, stamp: hold.stamp, passDir: hold.passDir };

  const settle = (exit: number, tail: string) => recordWakeResult(ws, held, { exit, outcome: wakeOutcomeOf(exit), tail, endedAtMs: Date.now() });

  const output = { tail: "" };

  try {
    const code = await checkOnce({ ...req, wake: { ...req.wake, onTail: (tail) => (output.tail = tail) } });
    const failure = code === 0 || output.tail ? undefined : failedOn(readFailures(metaDir()), { repo, command, dir: hold.passDir }, hold.stamp);
    settle(code, code === 0 ? "" : (output.tail || failure?.tail || "").split("\n").slice(-WAKE_TAIL_LINES).join("\n"));

    return code;
  } catch (e) {
    settle(1, errorMessage(e));
    throw e;
  }
}

type RepoShell = ReturnType<typeof inRepoShell>;

type CheckWho = Parameters<typeof runCheck>[1];

type CheckSettings = RepoShell["config"]["checkQueue"] & { timeoutSeconds: number };

type WakeSettings = ReturnType<typeof loadRootLayers>["checkWake"];

/** What one check run is, settled before it looks at the cache or the queue. */
interface CheckPlan {
  req: CheckRequest;
  ws: string;
  repo: string;
  command: string;
  config: RepoShell["config"];
  inv: RepoShell["inv"];
  who: CheckWho;
  settings: CheckSettings;
  hold: ReturnType<typeof parseHold>;
}

/** Fails for a command the queue never runs: a package runner, or chained commands. */
function refuseUnrunnable(cmd: string[], repo: string) {
  const runner = runnerRefusal(cmd.join(" "));

  if (runner) {
    fail(runner);
  }

  const chained = chainRefusal(cmd, repo);

  if (chained) {
    fail(chained);
  }
}

/** Fails on an unscoped command under `check-scope.mode: enforce`, and warns under `warn`. */
function enforceScope(config: RepoShell["config"], cmd: string[], command: string) {
  const scope = config.checkScope;
  const refusal = scope.mode === CheckScopeMode.Off ? undefined : scopeRefusal(cmd, scope.maxProjects, process.env);

  if (refusal && scope.mode === CheckScopeMode.Enforce) {
    fail(refusalMessage(`overbridge check refused: ${command}`, refusal));
  }

  if (refusal) {
    log(refusalMessage(`overbridge check: unscoped, running it anyway (check-scope.mode: warn): ${command}`, refusal));
  }
}

/** The queue ticket's owner and priority for this run. */
function whoFor(ws: string, repo: string, command: string, heavy: boolean, config: RepoShell["config"]): CheckWho {
  const cls = workspaceClass(claimContexts(ws, repo, config), worklistFacts);
  const who: CheckWho = { ws, repo, command };

  if (heavy) who.heavy = true;

  if (cls) {
    who.priority = cls.name;
    who.rank = cls.rank;
    who.icon = cls.icon;
  }

  return who;
}

function planCheck(req: CheckRequest): CheckPlan {
  const ws = requireWs(req.wsOpt);
  const repo = checkRepo(ws, req.repoArg);

  refuseUnrunnable(req.cmd, repo);

  const { config, inv } = inRepoShell(ws, repo, req.cmd, (repoConfig, cwd, dir) => withLocalBin(req.cmd, cwd, dir, repoConfig.checkQueue.binDirs));

  if (req.stdoutFile) inv.stdout = req.stdoutFile;

  const command = req.cmd.map(shellQuote).join(" ");

  enforceScope(config, req.cmd, command);

  const heavyRun = isHeavy(req.cmd);
  const limit = timeoutFor(config.checkQueue, command, heavyRun, estimateFor(readEstimates(metaDir()), repo, command));
  const tooLong = timeoutRefusal(req.timeoutSeconds, limit.seconds);

  if (tooLong) {
    fail(tooLong);
  }

  const settings = { ...config.checkQueue, timeoutSeconds: req.timeoutSeconds ?? limit.seconds };

  if (req.timeoutSeconds === undefined && limit.source !== TimeoutSource.Default) {
    log(`overbridge check: time limit ${limit.seconds}s (${limit.source}): ${command}`);
  }

  return { req, ws, repo, command, config, inv, who: whoFor(ws, repo, command, heavyRun, config), settings, hold: parseHold(process.env[HOLD_ENV]) };
}

/** The content stamp a pass or failure of this run is filed under. */
interface Stamping {
  meta: string;
  inputs: RepoShell["config"]["checkInputs"][string] | undefined;
  passDir: string;
  stamp: string | undefined;
  currentStamp: () => string | undefined;
}

function stampingFor(plan: CheckPlan): Stamping {
  const { ws, repo, command, config, inv, req } = plan;
  // a check that passed on exactly this content has nothing new to say; --force runs it anyway
  const meta = metaDir();
  // a command that reads another ref (`--changed origin/main`) can change its answer with the tree unchanged
  const worktree = worktreePath(ws, repo);
  const inputs = Object.hasOwn(config.checkInputs, command) ? config.checkInputs[command] : undefined;
  // a command with `check-inputs` is stamped by those files alone; any other by the whole tree
  // a command naming a ref is stamped by the tree and what each ref resolves to now, so a hook rerunning it after a pass is skipped
  const readsRef = READS_A_REF.test(command);

  const refReuse = readsRef && !inputs && config.checkQueue.reuseRefChecks;

  const currentStamp = () => {
    if (inputs) return worktreeInputsStamp(worktree, inputs);

    const tree = worktreeTree(worktree);

    return refReuse && tree !== undefined ? refStamp(tree, command, (ref) => resolveRef(inv.cwd, ref)) : tree;
  };

  const stamp = req.force || (readsRef && !refReuse) ? undefined : currentStamp();

  if (inputs && !req.force && stamp === undefined && !readsRef) {
    log(`overbridge check: check-inputs for this command matched no readable file (or git ls-files failed), so it runs without reuse: ${command}`);
  }

  // the same command in another directory of the repo is another check
  return { meta, inputs, passDir: relative(worktree, inv.cwd), stamp, currentStamp };
}

/** The exit code of an earlier pass or failure on this exact content (failures since `failuresSinceMs` only), or undefined when the check must run. */
function replayOf(plan: CheckPlan, st: Stamping, failuresSinceMs: number): number | undefined {
  const { ws, repo, command } = plan;
  const { meta, inputs, passDir, stamp } = st;

  if (stamp !== undefined && passedOn(readPasses(meta), repo, command, stamp, passDir)) {
    log(`overbridge check: already passed on ${inputs ? "these exact inputs" : "this exact tree"}, not running it again (--force runs it anyway): ${command}`);
    recordCheckOutcome(ws, checkKey(repo, redactCommand(command)), CheckResult.Passed);

    return 0;
  }

  // a check that failed on exactly this content fails again: replay it, unless --fresh or --force
  const cached = stamp !== undefined ? failedOn(readFailures(meta), { repo, command, dir: passDir }, stamp) : undefined;

  if (!cached || cached.atMs < failuresSinceMs) {
    return undefined;
  }

  log(replayLine(cached.exit, Date.now() - cached.atMs, inputs ? ReplayScope.Inputs : ReplayScope.Tree, command));

  if (cached.tail) log(`--- last output of that run ---\n${cached.tail}\n---`);

  log(failureMarker(failureKind(cached.exit, command), true));
  recordCheckOutcome(ws, checkKey(repo, redactCommand(command)), CheckResult.Failed);

  return cached.exit;
}

/** Whether an agent's run may end its turn and be woken when it finishes, and under which batch. */
interface WakePlan {
  agent: boolean;
  wakeConfig: WakeSettings | undefined;
  batch: string;
  holdStamp: string | undefined;
}

function wakePlanOf(plan: CheckPlan, st: Stamping): WakePlan {
  const { hold, inv, req } = plan;
  const agent = !!process.env.CLAUDECODE;
  const wakes = agent && !hold ? loadRootLayers().checkWake : undefined;
  const wakeConfig = wakes?.enabled && (!inv.stdout || req.wake?.batch !== undefined) ? wakes : undefined;

  return { agent, wakeConfig, batch: req.wake?.batch ?? newBatchId(), holdStamp: st.stamp ?? (wakeConfig ? st.currentStamp() : undefined) };
}

/** Records the wake for `wakeStamp`; false when it could not be recorded (its lock is held), so the agent is not told to end its turn. */
function awaitWake(plan: CheckPlan, st: Stamping, wp: WakePlan, wakeStamp: string): boolean {
  if (!registerWake(plan.ws, wp.batch, { repo: plan.repo, command: plan.command, stamp: wakeStamp, passDir: st.passDir })) {
    return false;
  }

  plan.req.wake?.onQueued?.();
  log(wakeMessage(plan.command));

  return true;
}

/** Waits for another process's detached run of this check; its exit code when there is one to give, else undefined to run it here. */
async function joinHolder(plan: CheckPlan, st: Stamping, wp: WakePlan, holder: NonNullable<ReturnType<typeof liveHolder>>): Promise<number | undefined> {
  const { command, settings } = plan;
  const joinedAtMs = Date.now();
  const mins = Math.max(0, Math.round((joinedAtMs - holder.queuedAtMs) / 60_000));
  log(`overbridge check: joining the detached run of this check queued ${mins} min ago on this exact tree, rather than queueing it twice: ${command}`);
  const joinSeconds = wp.agent ? AGENT_JOIN_SECONDS : settings.waitSeconds + settings.timeoutSeconds;
  const ended = await awaitHolder(holder, joinedAtMs + joinSeconds * 1_000, pidAlive);

  if (!ended) {
    log(detachedMessage(command));

    return CheckExit.GaveUp;
  }

  const joined = replayOf(plan, st, joinedAtMs);

  if (joined !== undefined) {
    return joined;
  }

  if (wp.agent) {
    log(`overbridge check: the detached run ended with no result (it timed out, was stopped, or files changed before its turn); run the command again to queue it anew: ${command}`);

    return CheckExit.GaveUp;
  }

  return undefined;
}

/** Queues the check, waiting less than usual for an agent that will be woken. */
function runQueued(plan: CheckPlan, st: Stamping, wp: WakePlan, tail: Parameters<typeof runCheck>[3]): Promise<number> {
  const { hold, settings, req } = plan;
  // an agent's Bash call ends at a fixed limit: give up in time to say why, rather than die mid-wait
  const runOptions = hold ? { queuedAtMs: hold.queuedAtMs, hold: { stamp: hold.stamp, passDir: hold.passDir }, stillCurrent: () => st.currentStamp() === hold.stamp } : {};
  const agentWait = !wp.wakeConfig || wp.holdStamp === undefined ? agentWaitSeconds(settings) : req.wake?.detachNow ? 0 : Math.min(agentWaitSeconds(settings), wp.wakeConfig.agentWaitSeconds);

  return runCheck(plan.inv, plan.who, wp.agent && !hold ? { ...settings, waitSeconds: agentWait } : settings, tail, runOptions);
}

/** An agent's run that gave up waiting is left to a detached holder; true when it was (the caller returns `code`). */
function detachedToHolder(plan: CheckPlan, st: Stamping, wp: WakePlan, code: number, startedMs: number): boolean {
  const { holdStamp } = wp;

  if (code !== CheckExit.GaveUp || !wp.agent || plan.hold || holdStamp === undefined) return false;

  const woken = !!wp.wakeConfig && awaitWake(plan, st, wp, holdStamp);

  if (plan.inv.stdout && !woken) return false;
  const { repo, ws, req } = plan;

  if (!liveHolder(plan.who, { stamp: holdStamp, passDir: st.passDir })) {
    spawnHolder({ repo, ws, cmd: req.cmd, cwd: process.cwd(), timeoutSeconds: req.timeoutSeconds, fresh: !!req.fresh, force: !!req.force, hold: { queuedAtMs: startedMs, stamp: holdStamp, passDir: st.passDir } });
  }

  if (!woken) {
    log(detachedMessage(plan.command));
  }

  return true;
}

/** Files a pass or a replayable failure under the content stamp, but only when the content did not change during the run. */
function recordResult(plan: CheckPlan, st: Stamping, code: number, tailText: string) {
  const { stamp, meta, passDir } = st;
  const { repo, command } = plan;

  // the stamp is read again after the run: a check that edits files (a formatter), or an edit made while it queued or ran, records nothing (no pass, no failure)
  if (stamp === undefined) return;
  const after = st.currentStamp();

  if (shouldRecord(code, stamp, after)) {
    recordPass(meta, { repo, command, dir: passDir }, stamp);
    recordFailure(meta, repo, command, undefined, passDir);
  } else if (after === stamp && replayableFailure(code, tailText)) {
    recordFailure(meta, repo, command, { tree: stamp, atMs: Date.now(), exit: code, tail: tailText }, passDir);
  } else if (after === stamp && code > 0 && code < 75) {
    // the command ran to an end that cannot be replayed (another exit, or a network failure): an older failure on this tree no longer stands
    recordFailure(meta, repo, command, undefined, passDir);
  }
}

/** An exit code when a wake or another process's detached run settles this check before it is queued; undefined to queue it. */
async function beforeQueueing(plan: CheckPlan, st: Stamping, wp: WakePlan): Promise<number | undefined> {
  const holder = wp.holdStamp === undefined || plan.hold ? undefined : liveHolder(plan.who, { stamp: wp.holdStamp, passDir: st.passDir });

  if (holder && wp.wakeConfig && wp.holdStamp !== undefined && awaitWake(plan, st, wp, wp.holdStamp)) {
    return CheckExit.GaveUp;
  }

  return holder ? joinHolder(plan, st, wp, holder) : undefined;
}

/**
 * The buffer the output goes through: one that holds everything under --quiet/--tail/--grep (printed filtered at the end whatever the terminal),
 * else one that keeps the tail a failure replays, but only when neither stream is a terminal (a tee would take its colours) and stdout is not a file.
 */
interface OutputBuffers {
  captured: CaptureBuffer | undefined;
  tail: CaptureBuffer | TailBuffer | undefined;
}

function outputBuffers(plan: CheckPlan, st: Stamping): OutputBuffers {
  const captured = hasView(plan.req.view ?? {}) && !plan.inv.stdout ? new CaptureBuffer() : undefined;
  const keepsTail = (st.stamp !== undefined || plan.hold) && !plan.inv.stdout && !process.stdout.isTTY && !process.stderr.isTTY;

  return { captured, tail: captured ?? (keepsTail ? new TailBuffer() : undefined) };
}

/** Prints what `--quiet`, `--tail` or `--grep` kept of the run's output, and the one-line pass under `--quiet`. */
function printCaptured(plan: CheckPlan, captured: CaptureBuffer, code: number, startedMs: number) {
  const view = plan.req.view ?? {};
  const shown = renderOutput(captured.output(), code, view);

  if (shown) log(shown);

  if (code === 0 && view.quiet) log(`overbridge check passed in ${Math.round((Date.now() - startedMs) / 1000)}s: ${plan.command}`);
}

async function checkOnce(req: CheckRequest): Promise<number> {
  const plan = planCheck(req);
  const st = stampingFor(plan);
  const before = replayOf(plan, st, req.fresh ? Number.POSITIVE_INFINITY : 0);

  if (before !== undefined) {
    return before;
  }

  const wp = wakePlanOf(plan, st);
  const early = await beforeQueueing(plan, st, wp);

  if (early !== undefined) {
    return early;
  }

  const { captured, tail } = outputBuffers(plan, st);
  const startedMs = Date.now();
  const code = await runQueued(plan, st, wp, tail);

  if (detachedToHolder(plan, st, wp, code, startedMs)) return code;
  const tailText = tail?.tail() ?? "";

  recordResult(plan, st, code, tailText);
  req.wake?.onTail?.(tailText);

  if (captured) printCaptured(plan, captured, code, startedMs);

  if (code !== 0) log(failureMarker(failureKind(code, plan.command), false));

  return code;
}

/** `overbridge check [repo] --assertions [--base ref]`: the assertion-density gate over what the branch changed (see `src/assertion-gate.ts`). */
export function checkAssertionsCmd(repoArg: string | undefined, o: { base?: string | undefined }, wsOpt?: string): number {
  const ws = requireWs(wsOpt);
  const repo = checkRepo(ws, repoArg);
  const worktree = worktreePath(ws, repo);
  const config = loadRepoConfig(worktree, repo);

  return runAssertions(
    { base: o.base ?? `origin/${git.defaultBranch(getRepo(repo))}`, mode: config.checkAssertions.mode, helpers: config.checkAssertions.helpers },
    {
      git: (args) => {
        const r = Bun.spawnSync({ cmd: ["git", "-C", worktree, ...args], stdout: "pipe", stderr: "pipe" });

        return r.exitCode === 0 ? r.stdout.toString() : undefined;
      },
      readFile: (path) => {
        const full = join(worktree, path);

        return existsSync(full) ? readFileSync(full, "utf8") : undefined;
      },
      log,
    },
  );
}

/** Where `check --pre-commit` records the last commit and base it passed on, per repo, so the pre-push hook does not run it twice. */
const preCommitPassFile = (ws: string): string => join(ensureWsTmp(ws), "pre-commit-pass.json");

function readPreCommitPasses(ws: string): Record<string, string> {
  try {
    const parsed: unknown = JSON.parse(readFileSync(preCommitPassFile(ws), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]) => (isString(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/**
 * `overbridge check [repo] --pre-commit [--base ref] [--force]`: the repo's pre-commit tools over every file the branch changed since
 * `base`, as one normal check. Agent commits skip that hook (`src/git-hook.ts`), so ship-pr and the forwarded pre-push hook run it
 * here instead; a pass on the same commit and base, with a clean tree, is not run again.
 */
export async function checkPreCommitCmd(repoArg: string | undefined, o: { base?: string | undefined }, wsOpt?: string, timeoutSeconds?: number, force = false): Promise<number> {
  const ws = requireWs(wsOpt);
  const repo = checkRepo(ws, repoArg);
  const worktree = worktreePath(ws, repo);
  const replacement = preCommitReplacement(worktree, loadRepoConfig(worktree, repo).preCommit);

  if (replacement === undefined) {
    log(`overbridge check --pre-commit: commits in ${repo} run its pre-commit hook as usual (there is none, \`pre-commit.skip\` is false, or nothing replaces it), so there is nothing to run`);

    return 0;
  }

  const base = o.base ?? branchBase(worktree, repo);
  const command = withBase(replacement, base);
  const split = splitCommand(command);
  const words = "segments" in split && split.segments.length === 1 ? split.segments[0] : undefined;

  if (!words) {
    fail(`overbridge check --pre-commit: '${command}' is not one simple command, so overbridge check cannot run it; set \`pre-commit.run\` in overbridge.yml to one command, such as a package script`);
  }

  const revs = run(["git", "rev-parse", "HEAD", base], { cwd: worktree }).stdout.split("\n");
  const stamp = revs.length === 2 ? `${revs.join(":")}:${command}` : undefined;
  const clean = () => run(["git", "status", "--porcelain"], { cwd: worktree }).stdout === "";

  if (!force && stamp !== undefined && readPreCommitPasses(ws)[repo] === stamp && clean()) {
    log(`overbridge check --pre-commit: already passed on this commit and base, not running it again (--force runs it anyway): ${command}`);

    return 0;
  }

  const code = await check({ repoArg: repo, cmd: words, wsOpt, timeoutSeconds, force });

  if (code !== 0) {
    return code;
  }

  if (!clean()) {
    log("overbridge check --pre-commit: the tools changed files; commit them, and the next run checks the new commit");

    return 0;
  }

  if (stamp !== undefined) {
    writeFileSync(preCommitPassFile(ws), JSON.stringify({ ...readPreCommitPasses(ws), [repo]: stamp }));
  }

  return 0;
}

/**
 * `overbridge check [repo] --changed [--base ref] [--targets a,b]`: every changed project's lint, typecheck and test, each run to the
 * end, then one summary (see `src/check-changed.ts`). Each step is a normal `overbridge check`, so the queue, scope rules and time limit apply.
 */
export async function checkChangedCmd(repoArg: string | undefined, o: { base?: string | undefined; targets?: string[] | undefined }, wsOpt?: string, timeoutSeconds?: number): Promise<number> {
  const ws = requireWs(wsOpt);
  const repo = checkRepo(ws, repoArg);
  const worktree = worktreePath(ws, repo);
  const config = loadRepoConfig(worktree, repo);
  const dir = ensureWsTmp(ws);
  let n = 0;
  const batch = newBatchId();
  const wakes = !!process.env.CLAUDECODE && loadRootLayers().checkWake.enabled;
  let detached = false;

  const step = async (cmd: string[], kind: StepKind): Promise<StepResult> => {
    const file = join(dir, `check-changed-${process.pid}-${n++}.out`);
    const started = Date.now();
    let refusal = "";
    const marks = { queued: false };
    const wake = wakes && kind === StepKind.Target ? { batch, detachNow: detached, onQueued: () => (marks.queued = true) } : {};

    // a refusal (scope, chain, time limit) throws; it is this step's failure, not the end of the run
    const code = await check({ repoArg: repoArg ?? repo, cmd, wsOpt, timeoutSeconds, force: true, stdoutFile: file, wake }).catch((e: Error) => {
      refusal = errorMessage(e);

      return 1;
    });

    const wallMs = Date.now() - started;
    const output = refusal || (existsSync(file) ? readFileSync(file, "utf8") : "");
    rmSync(file, { force: true });

    const lastCheck = historyStore()
      .read(ws, started)
      .flatMap((r) => (r.kind === "check" ? [r] : []))
      .at(-1);

    const queued = marks.queued && code === CheckExit.GaveUp;

    if (queued) {
      detached = true;
    }

    return { code, output, wallMs, queuedMs: lastCheck?.queuedMs, queued };
  };

  // the gate is a text scan of the diff: run it first and fold its exit code into the run's
  const assertionsCode = checkAssertionsCmd(repoArg, { base: o.base }, wsOpt);

  const code = await checkChanged(
    { repo, base: o.base ?? `origin/${git.defaultBranch(getRepo(repo))}`, targets: o.targets ?? DEFAULT_TARGETS, nx: existsSync(join(worktree, "nx.json")), commands: config.commands, split: config.checkChanged.split, testArgs: config.checkChanged.testArgs },
    { step, log },
  );

  return code !== 0 ? code : assertionsCode;
}

/** What `overbridge check --graph-build` takes besides the target. */
export interface GraphBuildArgs {
  target: string;
  projects?: string[] | undefined;
  only?: boolean | undefined;
  affected?: boolean | undefined;
  base?: string | undefined;
}

/** `overbridge check [repo] --graph-build <target>`: each project's target as its own check, dependencies first, stopping at the first failure. */
export async function checkGraphBuild(repoArg: string | undefined, args: GraphBuildArgs, wsOpt?: string, timeoutSeconds?: number, force = false): Promise<number> {
  const ws = requireWs(wsOpt);
  const graphFile = join(ensureWsTmp(ws), `nx-graph-${process.pid}.json`);

  return graphBuild(
    { target: args.target, projects: args.projects, only: args.only, affected: args.affected, base: args.base, graphFile, affectedFile: `${graphFile}.affected` },
    // a step that prints to a file is always run: a pass on this tree would leave the file empty
    { step: (cmd, stdout) => check({ repoArg, cmd, wsOpt, timeoutSeconds, force: force || stdout !== undefined, stdoutFile: stdout }), read: readGraphFile, remove: removeGraphFile, log },
  );
}

/** Every claimed repo of `ws` for its class; `repo`'s config is already loaded, and a repo whose config fails to load is left out. */
function claimContexts(ws: string, repo: string, config: ProjectConfig): ClaimContext[] {
  return Object.entries(getWorkspace(readState(), ws).repos).flatMap(([name, claim]): ClaimContext[] => {
    const dir = worktreePath(ws, name);

    try {
      return [{ config: name === repo ? config : loadRepoConfig(dir, name), dir, branch: claim.branch, repo: name }];
    } catch (e) {
      log(`overbridge check: ${name}'s config did not load, so its class is left out of ${ws}'s: ${errorMessage(e)}`);

      return [];
    }
  });
}

/** `overbridge ahead`: the workspaces whose branch is ahead of the default branch. */
export function ahead(json: boolean) {
  const rows = aheadRows();

  if (json) return console.log(JSON.stringify(rows, null, 2));

  if (!rows.length) return console.log("no workspace is ahead of its default branch");
  table(
    ["ws", "repo", "branch", "ahead", "behind", "pr", "last commit", ""],
    rows.map((r) => [r.ws, r.repo, r.branch, String(r.ahead), String(r.behind), r.pr ? `#${r.pr}` : "", r.lastCommit.slice(0, 10), r.dirty ? "dirty" : ""]),
  );
}

/** `overbridge phase <phase> [--stack n/m]`: record this workspace's phase before its PR exists; `--clear` forgets it. */
export function phase(args: string[], stack: string | undefined, clear: boolean) {
  const ws = requireWs();

  if (clear) return clearPhase(ws);
  const [name, ...extra] = args;
  const known = PHASES.find((p) => p === name);

  if (!known || extra.length) fail(`usage: overbridge phase <${PHASES.join("|")}> [--stack n/m] | --clear`);
  const layer = stack === undefined ? undefined : (parseLayer(stack) ?? fail("--stack takes the layer and the stack size, like 2/3"));

  if (layer && known !== "implement") fail("--stack only applies to the implement phase");

  // planning starts new work: the last item's checks and reviews no longer describe it
  if (known === "plan") {
    clearLocalFacts(ws);
  }

  writePhase(ws, known, layer);
}

export function table(header: string[], rows: string[][]) {
  const all = [header, ...rows];
  const widths = header.map((_, i) => Math.max(...all.map((r) => (r[i] ?? "").length)));

  for (const r of all) console.log(r.map((c, i) => (c ?? "").padEnd(widths[i]!)).join("  ").trimEnd());
}

/**
 * The file a `config` command targets (the arg, else the git root of the cwd) and the repo it belongs to,
 * which picks the root config's `repos.<name>` layer.
 */
export function configTarget(arg?: string): { file: string; repo?: string } {
  const given = resolve(arg ?? (run(["git", "rev-parse", "--show-toplevel"]).stdout || process.cwd()));
  const isFile = existsSync(given) && statSync(given).isFile();
  const file = isFile ? given : configPath(given);
  const repo = repoOf(isFile ? dirname(given) : given);

  return repo === undefined ? { file } : { file, repo };
}

/** Refuse a root config whose `bindings` take a key their pane already uses (`bindingConflicts`). */
function failOnBindingConflicts(file: string, bindings: Bindings | undefined) {
  const conflicts = bindingConflicts(bindings);

  if (conflicts.length) fail(`${file}:\n${conflicts.map((line) => `  ${line}`).join("\n")}`);
}

/**
 * Check a repo's config with the root config's layers, or the root `config.yml` alone when that is the
 * target. Either file may be missing, but not both. A binding on a key its pane already uses fails the root config's own
 * check. A repo's check only warns about it: the pane ignores that binding, and a key a later release adds must not stop
 * every repo's check (which the dev-loop skills run) until the user moves their binding.
 */
export function configCheck(arg?: string) {
  const { file, repo } = configTarget(arg);
  const rootFile = rootConfigPath();

  if (file === rootFile) {
    if (!existsSync(file)) fail(`${file} does not exist`);
    failOnBindingConflicts(file, loadRootLayers(file).bindings);

    return log(`${file}: ok`);
  }

  const present = [file, rootFile].filter((f) => existsSync(f));

  if (!present.length) fail(`${file} does not exist`);
  const config = loadConfigFile(file, repo);

  if (existsSync(rootFile)) {
    bindingConflicts(loadRootLayers(rootFile).bindings).forEach((line) => log(`warning: ${rootFile}: ${line}; the pane ignores this binding`));
  }

  checkClassNames(config.checkQueue, config.checkQueue.classes).forEach((line) => log(`warning: ${line}; it falls back to the default class`));

  if (existsSync(file) && setsRootOnlyTimeout(parseYaml(readFileSync(file, "utf8"), file))) {
    log(`warning: ${file}: check-queue.timeout-seconds is ignored; only the root config.yml sets the check time limit`);
  }

  log(`${present.join(" + ")}: ok`);
}

/** The resolved config as JSON. Which files went into it goes to stderr. */
export function configShow(arg?: string) {
  const { file, repo } = configTarget(arg);
  const present = [file, rootConfigPath()].filter((f) => existsSync(f));
  log(present.length ? `from ${present.join(" + ")}` : `${file} not found; showing defaults`);
  console.log(JSON.stringify(loadConfigFile(file, repo), null, 2));
}

/** Print one resolved value: strings bare, everything else as JSON. Exits non-zero when the key is unset. */
export function configGet(key: string, arg?: string) {
  const { file, repo } = configTarget(arg);
  const value = getConfigValue(loadConfigFile(file, repo), key);

  if (value === undefined) fail(`${key} is not set`);
  console.log(Array.isArray(value) || isRecord(value) ? JSON.stringify(value) : String(value));
}
