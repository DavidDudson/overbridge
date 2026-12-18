import { AgentKind } from "./agent-kind";
import { matchingRule } from "./agent-rules";
import { checkout, createWorkspace, holdings, removeWorkspace } from "./commands";
import { getRepo, type RepoSpec } from "./config";
import { type BranchFacts, branchStamp, needsStamp, type UniqueMode } from "./branch-unique";
import * as git from "./git";
import { thaw, thawDeps } from "./icebox";
import { barePath, currentWorkspace, NAME_RE, worktreePath } from "./paths";
import { agyPluginProblems } from "./agy";
import { type PluginProblems, pluginProblems, requiredSkillProblems } from "./plugins";
import { providerFor } from "./pm";
import { ownerRepo } from "./repo-slug";
import type { Provider } from "./pm/provider";
import { CONFIG_FILE, loadRootLayers, ROOT_CONFIG_FILE } from "./project-config";
import { scaffold } from "./scaffold";
import { switchTab } from "./sidebar";
import { defaultMux, type Mux } from "./mux";
import { requireAgent } from "./agent-verify";
import { requireTab, TabFocus } from "./tab";
import { cover, hasGhStack, localStacks } from "./stack";
import { agentOf, type Claim, claimOwner, holderNote, isIceboxed, isRemoving, isTaskClaim, readState, type ReboundFrom, type State, TASK_BRANCH_PREFIX } from "./state";
import { fail, log, must, run } from "./util";
import { committedConfig } from "./committed-config";
import { clearLocalFacts } from "./progress-facts";


function providerForRepo(spec: RepoSpec): Provider {
  const pm = committedConfig(spec).projectManagement;

  if (!pm) fail(`${spec.name}: no project-management in ${CONFIG_FILE} on ${git.defaultBranch(spec)} or in the root ${ROOT_CONFIG_FILE}`);

  return providerFor(pm, barePath(spec.name));
}

/** The prompt a caller passed, and the one a newly opened tab falls back to without it. */
type TabPrompt = { prompt?: string; defaultPrompt?: string };

/** A new workspace's tab prompts, and the agent it runs when `--agent` or an `agent-rules` entry named one. */
type NewTab = TabPrompt & { agent?: AgentKind; zeroComments?: boolean };

/** The work item a new workspace is for, which `agent-rules` match against. */
type ItemRef = { provider: Provider; id: string };

/**
 * Bring `ws`'s tab to the front, since you asked for it, opening one with `prompt` (else `defaultPrompt`) when
 * it has none (an iceboxed workspace is thawed instead, its agent reading the handoff and then `prompt`). An open tab already has its agent, so only an explicit `prompt` is reported as not sent.
 */
export function showTab(ws: string, prompts: TabPrompt = {}, mux: Mux = defaultMux()) {
  const w = readState().workspaces[ws];

  if (w && isRemoving(w)) {
    fail(`${ws} is being removed, so it gets no tab; once it is gone its claims are free`);
  }

  if (isIceboxed(w)) {
    // an iceboxed workspace has no tab and its agent has a handoff to read, so asking for it thaws it
    thaw(ws, { prompt: prompts.prompt }, thawDeps(mux));

    return;
  }

  if (mux.inSession() && mux.tabs().includes(ws)) {
    switchTab(ws, mux);

    if (prompts.prompt) {
      log(`${ws} already has a tab; prompt not sent`);
    }

    return;
  }

  requireTab(ws, prompts.prompt ?? prompts.defaultPrompt, TabFocus.Foreground, mux);
  requireAgent(ws, mux, undefined, prompts.prompt ?? prompts.defaultPrompt);
}

/** What `start` may inject: the provider, the multiplexer, the plugin check, `--here` and `--agent`. */
type StartDeps = {
  provider?: Provider;
  mux?: Mux;
  plugins?: () => PluginProblems;
  here?: boolean;
  agent?: AgentKind;
  zeroComments?: boolean;
  /** `--unique`: stamp the branch name even when the plain one is free. */
  unique?: boolean;
  /** Epoch milliseconds for the stamp. */
  now?: () => number;
  /** What is known about a branch name; default reads the bare repo, `gh` and the claims. */
  facts?: (branch: string) => BranchFacts;
  /** `branch.unique`; default the repo's committed config. */
  mode?: UniqueMode;
};

/**
 * `overbridge start <repo> <id>`: the work item gets its own workspace, named by its provider
 * (`ENG-123`, `gh-app-12`), holding `repo` on the item's branch, in a new tab opened in the background
 * whose agent runs `/loop-item`. An item that already has a workspace, by name or by claim, gets its tab
 * focused, or opened when it has none.
 *
 * Run inside a workspace that holds `repo` on a `task/` branch with no PR (a ticket writer, a spike), it re-binds
 * that workspace to the item instead: the item's branch is claimed in place, carrying the task branch's commits
 * and uncommitted work, and no tab opens. `here` (`--here`) does the same from any workspace whose worktree is
 * clean, on a fresh branch from the default branch.
 */
export function start(repo: string, id: string, prompt?: string, deps: StartDeps = {}) {
  const spec = getRepo(repo);
  git.fetchOnce(spec);
  const provider = deps.provider ?? providerForRepo(spec);
  const title = provider.title(id) ?? fail(`${id}: not found in ${provider.name}`);
  const name = provider.workspaceName(id, repo);

  if (!NAME_RE.test(name)) fail(`invalid workspace name '${name}' for ${id}`);
  const prompts: NewTab = { prompt, defaultPrompt: `/loop-item ${id}` };

  const state = readState();
  const branch = startBranch(spec, repo, { provider, id, title }, state, deps);
  const ws = currentWorkspace();
  const claim = ws ? state.workspaces[ws]?.repos[repo] : undefined;

  if (ws && claim && claim.branch !== branch && (deps.here || isTaskClaim(claim))) {
    rebind(ws, repo, id, branch, claim);

    if (prompt) log(`${ws} already has its agent; prompt not sent`);

    return console.log(ws);
  }

  const holder = workspaceOf(state, repo, branch, provider);

  // a re-bind opens no tab, so the plugin check waits until the target is known
  if (holder) {
    requirePlugins(deps.plugins, agentFor(holder, deps.agent));
    log(`${id} is in ${holder}`);
    showTab(holder, prompts, deps.mux);

    return console.log(holder);
  }

  openWorkspace({ name, repo, branch }, { ...prompts, agent: newAgent(name, deps.plugins, deps.agent, { provider, id }), zeroComments: deps.zeroComments }, deps.mux);
}

/** The item a branch is named for. */
interface BranchItem {
  provider: Provider;
  id: string;
  title: string;
}

/** A taken branch name that is not live gets a time stamp (`branch.unique`, `--unique`); a workspace already holding the item keeps its name. */
function startBranch(spec: RepoSpec, repo: string, item: BranchItem, state: State, deps: StartDeps): string {
  const { provider, id, title } = item;
  const base = provider.branchName({ id, title });
  const mode = deps.mode ?? committedConfig(spec).branch.unique;

  if (mode === "never" && !deps.unique) return base;

  if (!deps.unique && workspaceOf(state, repo, base, provider)) return base;
  const facts = (deps.facts ?? ((b) => branchFacts(spec, repo, b, state)))(base);

  return needsStamp(mode, facts, deps.unique) ? provider.branchName({ id, title, stamp: branchStamp((deps.now ?? Date.now)()) }) : base;
}

/** The facts about `branch` in `repo`: refs and commits ahead of the default branch in the bare repo, PRs from `gh`, claims from `state`. */
function branchFacts(spec: RepoSpec, repo: string, branch: string, state: State): BranchFacts {
  const bare = barePath(repo);
  const remote = hasRef(repo, `refs/remotes/origin/${branch}`);
  const exists = remote || hasRef(repo, `refs/heads/${branch}`);
  const slug = ownerRepo(spec.url);

  // an unreadable PR state counts as a PR, so a failed `gh` keeps the plain name instead of stamping a live branch
  const hasPr = (prState: string) => {
    const r = slug ? run(["gh", "pr", "list", "-R", slug, "--head", branch, "--state", prState, "--json", "number", "--limit", "1"]) : undefined;

    return r === undefined ? false : !r.ok || (r.stdout.trim() !== "" && r.stdout.trim() !== "[]");
  };

  let ahead: number | undefined;

  if (exists) {
    const counted = run(["git", "-C", bare, "rev-list", "--count", `origin/${git.defaultBranch(spec)}..${remote ? "origin/" : ""}${branch}`]);
    ahead = counted.ok && /^\d+$/.test(counted.stdout) ? Number(counted.stdout) : undefined;
  }

  const claimed = Object.values(state.workspaces).some((w) => w.repos[repo]?.branch === branch);

  return { exists, openPr: exists && hasPr("open"), mergedPr: exists && hasPr("merged"), claimed, ahead };
}

/**
 * Move workspace `ws`'s claim on `repo` from `claim` to the item's `branch`, in place. A task branch is the
 * base, so its commits and uncommitted changes carry over, and it is deleted afterwards when the item branch
 * holds everything it had (`git branch -d` refuses otherwise, and the branch is kept). Any other claim must be
 * clean, since the item's branch then starts from the default branch and nothing carries over.
 */
/** What `checkout` is told about a re-bind: the base to carry work from and where the claim came from. */
interface CheckoutOptions {
  base?: string;
  reboundFrom?: ReboundFrom;
}

function rebind(ws: string, repo: string, id: string, branch: string, claim: Claim) {
  const wt = worktreePath(ws, repo);
  const old = claim.branch;
  const task = isTaskClaim(claim);

  if (!task && (git.isDirty(wt) || git.hasUnpushed(wt))) {
    fail(`${ws}/${repo} has uncommitted changes or unpushed commits${old ? ` on ${old}` : ""}; commit and push them, or run without --here`);
  }

  let reboundFrom: ReboundFrom | undefined;

  if (old) {
    reboundFrom = { branch: old };

    if (claim.pr !== undefined) reboundFrom.pr = claim.pr;
  }

  const checkoutOpts: CheckoutOptions = {};

  if (task) checkoutOpts.base = "HEAD";

  if (reboundFrom) checkoutOpts.reboundFrom = reboundFrom;

  checkout([repo, branch], ws, checkoutOpts);
  // the bar's checks and reviews were for the old branch
  clearLocalFacts(ws);

  if (task && old) {
    if (run(["git", "-C", wt, "branch", "-d", old]).ok) log(`deleted ${old}`);
    else log(`kept ${old}: it has commits not on ${branch}`);
  }

  log(`${ws}/${repo} now on ${id}`);
}

/** The workspace, if any, whose claim on `repo` is the item `branch` names; a workspace being removed does not count. */
function workspaceOf(s: State, repo: string, branch: string, provider: Provider): string | undefined {
  const id = provider.idFromBranch(branch);

  for (const [ws, w] of Object.entries(s.workspaces)) {
    const b = w.repos[repo]?.branch;

    if (b && !isRemoving(w) && (b === branch || (id !== undefined && provider.idFromBranch(b) === id))) return ws;
  }
}

/**
 * `overbridge start <repo> --task <slug> --prompt <text>`: work with no item yet, such as filing a ticket or a
 * spike. The workspace is named `slug` and holds `repo` on a new claimed `task/<slug>` branch; its agent starts
 * with `prompt`, since there is no item to read.
 */
export function startTask(repo: string, slug: string, prompt: string, deps: { mux?: Mux; plugins?: () => PluginProblems; agent?: AgentKind; zeroComments?: boolean } = {}) {
  if (!NAME_RE.test(slug)) fail(`invalid task name '${slug}': use letters, digits, '.', '_' and '-'`);

  if (!prompt.trim()) fail("a task needs --prompt: say what the workspace's Claude should do");
  requirePlugins(deps.plugins, agentFor(slug, deps.agent));
  const spec = getRepo(repo);
  git.fetchOnce(spec);
  openWorkspace({ name: slug, repo, branch: `${TASK_BRANCH_PREFIX}${slug}` }, { prompt, agent: deps.agent, zeroComments: deps.zeroComments }, deps.mux);
}

/** Plugin problems plus any required skill (gh-stack) the new tab's Claude would lack. */
function pluginAndSkillProblems(): PluginProblems {
  const p = pluginProblems();

  return { errors: [...p.errors, ...requiredSkillProblems()], warnings: p.warnings };
}

/** Suffix of the workspace name `startStack` derives from its bottom item. */
const STACK_SUFFIX = "-stack";

/** `ref` exists in `repo`'s bare clone. */
const hasRef = (repo: string, ref: string) => run(["git", "-C", barePath(repo), "show-ref", "--verify", "--quiet", ref]).ok;

/**
 * `overbridge start <repo> --stack <id1> <id2> ... [--name <slug>]`: ids in dependency order, bottom first. One
 * workspace (named `--name`, else the bottom item's workspace name plus `-stack`) holds `repo` with a `gh stack`
 * of one layer per item, each on its item's branch. The claim sits on the bottom branch and HEAD stays there;
 * `claimOwner` sees the other layers through gh-stack's catalog, so no other workspace can take any of them.
 * The tab's agent runs `/loop-item` for the bottom item and is told the layers above it are queued.
 */
export function startStack(
  repo: string,
  ids: string[],
  opts: { name?: string; prompt?: string; agent?: AgentKind; zeroComments?: boolean } = {},
  deps: { provider?: Provider; mux?: Mux; plugins?: () => PluginProblems; ghStack?: () => boolean } = {},
) {
  if (ids.length < 2) fail("a stack needs at least two items; use `overbridge start <repo> <id>` for one");
  const dup = ids.find((id, i) => ids.indexOf(id) !== i);

  if (dup) fail(`${dup} is listed twice in --stack`);

  if (!(deps.ghStack ?? hasGhStack)()) fail("gh-stack is not installed: run `gh extension install github/gh-stack`");
  const spec = getRepo(repo);
  git.fetchOnce(spec);
  const provider = deps.provider ?? providerForRepo(spec);

  // resolve every item before anything exists, so a typo in the last id leaves nothing behind
  const items = ids.map((id) => {
    const title = provider.title(id) ?? fail(`${id}: not found in ${provider.name}`);

    return { id, branch: provider.branchName({ id, title }) };
  });

  const branches = items.map((i) => i.branch);
  const same = branches.find((b, i) => branches.indexOf(b) !== i);

  if (same) fail(`two items map to branch ${same}`);

  const name = opts.name ?? `${provider.workspaceName(ids[0]!, repo)}${STACK_SUFFIX}`;

  if (!NAME_RE.test(name)) fail(`invalid workspace name '${name}'`);
  const item: ItemRef = { provider, id: ids[0]! };

  if (readState().workspaces[name]) {
    return openWorkspace({ name, repo, branch: branches[0]! }, { prompt: opts.prompt, agent: newAgent(name, deps.plugins, opts.agent, item), zeroComments: opts.zeroComments }, deps.mux);
  }

  // layers must be new: a branch already on origin belongs to checking out its existing PR or stack
  const remote = branches.find((b) => hasRef(repo, `refs/remotes/origin/${b}`));

  if (remote) fail(`${remote} already exists on origin; pull an existing stack with \`overbridge checkout ${repo} '#<pr>'\``);
  const stacks = localStacks(repo);
  const claimState = readState();
  const owner = claimOwner(claimState, repo, cover(stacks, branches), holdings(repo, stacks), name);

  if (owner) fail(`${repo} ${branches.join(" <- ")} (or a stack or issue it touches) is claimed by workspace ${owner}${holderNote(claimState, owner)}`);
  // after the cheap refusals, since agent-rules may read the bottom item and its parents
  const agent = newAgent(name, deps.plugins, opts.agent, item);

  const made = branches.filter((b) => !hasRef(repo, `refs/heads/${b}`));
  const layers = items.map((i, n) => `${n + 1}. ${i.id} (${i.branch})`).join("; ");
  const brief = `This workspace holds a gh stack of ${items.length} layers, bottom first: ${layers}. You start on layer 1; move up with 'gh stack up' and run 'overbridge pr ${repo}' after each move.`;
  openWorkspace(
    { name, repo, branch: branches[0]! },
    { prompt: opts.prompt, defaultPrompt: `/loop-item ${ids[0]}. ${brief}`, agent, zeroComments: opts.zeroComments },
    deps.mux,
    (wt) => {
      try {
        // the bottom branch exists already (the claim made it off origin's default); init adopts it and builds the rest
        must(["gh", "stack", "init", ...branches], { cwd: wt });
        // init leaves HEAD on the top layer; work and the claim begin at the bottom
        must(["git", "-C", wt, "switch", branches[0]!]);
      } catch (e) {
        undoStack(repo, wt, made);
        throw e;
      }
    },
  );
}

/** Drop a half-built local stack and the branches `startStack` created for it; nothing was pushed. */
function undoStack(repo: string, wt: string, made: string[]) {
  run(["git", "-C", wt, "switch", "--quiet", "--detach"]);
  run(["gh", "stack", "unstack", "--local"], { cwd: wt });

  for (const b of made) run(["git", "-C", barePath(repo), "branch", "-D", b]);
}

/** The agent workspace `name` runs: its own, else `explicit`, else the first matching `agent-rules` entry, else the root default. */
export const agentFor = (name: string, explicit: AgentKind | undefined, item?: ItemRef): AgentKind => chooseAgent(name, explicit, item).agent;

/** The agent a workspace runs, and whether the workspace already exists (so it keeps that agent). */
interface AgentChoice {
  agent: AgentKind;
  existing: boolean;
}

/** `agentFor`'s pick for workspace `name`. `item` is read only when a rule could apply. */
function chooseAgent(name: string, explicit: AgentKind | undefined, item: ItemRef | undefined): AgentChoice {
  const existing = readState().workspaces[name];

  if (existing) {
    return { agent: agentOf(existing), existing: true };
  }

  return { agent: explicit ?? ruledAgent(name, item), existing: false };
}

/** The first `agent-rules` entry's agent that matches `item`, else the root default. */
function ruledAgent(name: string, item: ItemRef | undefined): AgentKind {
  const { agent, agentRules } = loadRootLayers();

  if (!item || !agentRules.length) {
    return agent;
  }

  const facts = item.provider.facts(item.id);

  if (!facts) {
    log(`agent-rules: cannot read ${item.id} from ${item.provider.name}; ${name} runs the default agent, ${agent}`);

    return agent;
  }

  const index = matchingRule(agentRules, facts);

  if (index < 0) {
    return agent;
  }

  const ruleAgent = agentRules[index]!.agent;
  log(`agent-rules[${index}] matches ${item.id}: ${name} runs ${ruleAgent}`);

  return ruleAgent;
}

/** The agent to create workspace `name` with, after checking it can load the skills; undefined for an existing workspace unless `explicit`. */
function newAgent(name: string, plugins: (() => PluginProblems) | undefined, explicit: AgentKind | undefined, item: ItemRef): AgentKind | undefined {
  const { agent, existing } = chooseAgent(name, explicit, item);
  requirePlugins(plugins, agent);

  return existing ? explicit : agent;
}

/** The check that `agent` can load the overbridge skills. */
export const pluginCheckFor = (agent: AgentKind): (() => PluginProblems) => (agent === AgentKind.Agy ? agyPluginProblems : pluginAndSkillProblems);

/** Stop before any workspace exists when its agent could not load the overbridge skills; print the warnings. */
function requirePlugins(check: (() => PluginProblems) | undefined, agent: AgentKind) {
  const { errors, warnings } = (check ?? pluginCheckFor(agent))();

  if (errors.length) {
    fail(`the new tab's ${agent} would not have the overbridge skills, so a command such as /loop-item would be unknown:\n${errors.join("\n")}`);
  }

  warnings.forEach((w) => log(w));
}

/** The workspace to open: its name, the repo it holds and the branch it claims. */
interface WorkspaceSpot {
  name: string;
  repo: string;
  branch: string;
}

/**
 * Create workspace `name` holding `repo` on `branch` and open its tab in the background, or show its tab when it
 * already exists, since you asked for it.
 */
function openWorkspace(at: WorkspaceSpot, prompts: NewTab, mux: Mux = defaultMux(), setup?: (wt: string) => void) {
  const { name, repo, branch } = at;
  const existing = readState().workspaces[name];

  if (existing) {
    log(`${name} already exists`);

    if (prompts.agent && prompts.agent !== agentOf(existing)) log(`${name} runs ${agentOf(existing)}; --agent ${prompts.agent} applies only to a new workspace`);

    if (prompts.zeroComments !== undefined && existing.zeroComments !== undefined && prompts.zeroComments !== existing.zeroComments) log(`--${prompts.zeroComments ? "" : "no-"}zero-comments applies only to a new workspace`);

    showTab(name, prompts, mux);

    return console.log(name);
  }

  createWorkspace(name, [repo], prompts.agent, prompts.zeroComments);

  try {
    checkout([repo, branch], name);
    setup?.(worktreePath(name, repo));
  } catch (e) {
    // a refused claim must not leave an empty workspace behind
    removeWorkspace(name, true);
    throw e;
  }

  scaffold(name);
  requireTab(name, prompts.prompt ?? prompts.defaultPrompt, TabFocus.Background, mux);
  console.log(name);
  requireAgent(name, mux, undefined, prompts.prompt ?? prompts.defaultPrompt);
}
