import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { getRepo } from "./config";
import * as git from "./git";
import { loadRootLayers } from "./config-read";
import { clearBatch } from "./change-proposal-store";
import { currentWorkspace, metaDir, NAME_RE, worktreePath, wsDir } from "./paths";
import { type HookContext, runHooks } from "./hooks";
import { scaffold } from "./scaffold";
import { trustFolder } from "./claude-trust";
import { chain, cover, displayStacks, hasGhStack, localStacks, remoteStack, type Stack, stackOf } from "./stack";
import { type Claim, claimOwner, holderNote, getWorkspace, readState, withState, type WorkspaceState } from "./state";
import { AgentKind } from "./agent-kind";
import { agyTrust } from "./agy";
import { fail, log, must } from "./util";

/** What a workspace really holds in `repo`: its claim, its worktree head, and the stacks of either. */
const holdings = (repo: string, stacks: Stack[]) => (ws: string, c: Claim) =>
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
