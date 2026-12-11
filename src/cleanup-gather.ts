/**
 * `overbridge cleanup`: read what `cleanup-scan.ts` needs to know about every workspace and orphan folder (git, GitHub
 * and the work-item provider) and print each one's finding. It reports only; `overbridge rm` does the removing.
 */
import { isAdmin } from "./admin";
import { type AgentState, AT_REST, readAgentState } from "./agent-state";
import { classify, CleanupReason, CleanupVerdict, type Finding, type ItemFact, type PrFact, PrState, type RepoFacts, type WorkspaceFacts } from "./cleanup-scan";
import { table } from "./commands";
import { getRepo, loadRepos } from "./config";
import * as git from "./git";
import { isOrchestrationTab } from "./orchestration";
import { type Exec, scanInRounds } from "./cleanup-rounds";
import { orphanNames, strayFiles, worktreesIn } from "./orphan";
import { openProposals } from "./change-proposal-store";
import { barePath, metaDir, worktreePath, wsDir } from "./paths";
import { providerFor } from "./pm";
import type { Provider } from "./pm/provider";
import { loadRepoConfig } from "./project-config";
import { writeJsonAtomic } from "./progress-facts";
import { localStacks, stackOf } from "./stack";
import { type Claim, type CleanupMark, isRemoving, readState, type State, TASK_BRANCH_PREFIX } from "./state";
import { isJsonObject, type JsonObject, type JsonValue, numberField, parseJson, stringField } from "./json";
import { errorMessage, log, naturalSort, type RunResult, run, runAsync } from "./util";
import { existsSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";

/** Every outside read the scan makes, so tests need no git, `gh` or provider. */
export interface GatherDeps {
  exec: (cmd: string[], cwd: string) => RunResult;
  /** The repo's work-item provider, or undefined when it has none or its config does not load. */
  provider: (repo: string, wt: string) => Provider | undefined;
  /** The remote default branch, such as `origin/main`. */
  defaultRef: (repo: string) => string;
  agent: (ws: string) => AgentState | undefined;
  /** Whether `branch` is a layer of a gh stack with more than one layer. */
  stacked: (repo: string, branch: string | undefined) => boolean;
  strayFiles: (ws: string, repos: readonly string[]) => string[];
  openProposals?: (ws: string) => number;
}

/** A PR fact read by the scan stays valid this long, so a scan right after the sweep reuses what it read. */
export const PR_FACT_TTL_MS = 60_000;

/** The `gh` reads that name a PR's state; nothing else is cached (git facts always come straight from git). */
const isPrRead = (cmd: string[]) => cmd[0] === "gh" && ((cmd[1] === "pr" && (cmd[2] === "view" || cmd[2] === "list")) || (cmd[1] === "issue" && cmd[2] === "view") || (cmd[1] === "api" && /\/pulls(\/\d+|\?head=.*)?$|^search\/issues\?/.test(cmd[2] ?? "")));

/**
 * `run`, with a PR read answered from `store` while it is under `ttl`; an `immutable` entry (a merged PR) never expires.
 * A failed read is never cached or served stale. The sweep keeps the default in-memory store, so the server's sweep and
 * scans share one read. `cleanup` passes a store it loads from and saves to `cleanup-facts.json` (`loadFacts`/`saveFacts`),
 * not `values.json`, which these full PR payloads would grow for every process.
 */
export function cachedExec(exec: (cmd: string[], cwd: string) => RunResult, now: () => number = Date.now, store: Map<string, PrFactEntry> = PR_FACTS, ttl: number = PR_FACT_TTL_MS): (cmd: string[], cwd: string) => RunResult {
  return (cmd, cwd) => {
    if (!isPrRead(cmd)) return exec(cmd, cwd);
    const key = `${cwd}\0${cmd.join(" ")}`;
    const t = now();
    const hit = store.get(key);

    if (hit && (hit.immutable || t - hit.at < ttl)) return hit.failed ? { ok: false, code: 1, stdout: "", stderr: "an earlier read of this failed" } : { ok: true, code: 0, stdout: hit.stdout, stderr: "" };
    const r = exec(cmd, cwd);

    if (r.ok) {
      for (const [k, v] of store) if (!v.immutable && t - v.at >= ttl) store.delete(k);
      store.set(key, { at: t, stdout: r.stdout, immutable: isMergedRead(cmd, r.stdout) });
    } else if (isCommitPulls(cmd)) {
      // a commit GitHub does not know (never pushed) answers 422 every time; the scan reads that as unpushed work, so remembering it for the TTL only saves the call
      store.set(key, { at: t, stdout: "", failed: true });
    }

    return r;
  };
}

/** One cached PR read. `immutable` marks a merged PR, whose reads can never change, so it never expires. */
export interface PrFactEntry {
  at: number;
  stdout: string;
  immutable?: boolean;
  /** A failed read of a commit's PRs, kept for the TTL (see `cachedExec`). */
  failed?: boolean;
}

const isCommitPulls = (cmd: string[]) => cmd[0] === "gh" && cmd[1] === "api" && /\/commits\/[0-9a-f]+\/pulls$/.test(cmd[2] ?? "");

/** A read of one PR that is merged, or of the PRs holding a commit when one is merged: a merged PR never changes. */
function isMergedRead(cmd: string[], stdout: string): boolean {
  const api = cmd[2] ?? "";

  if (!/\/pulls\/\d+$/.test(api) && !/\/commits\/[0-9a-f]+\/pulls$/.test(api)) return false;
  const value = parse(stdout);

  return Array.isArray(value) ? value.some((pr) => isJsonObject(pr) && !!pr.merged_at) : isJsonObject(value) && !!value.merged_at;
}

const PR_FACTS = new Map<string, PrFactEntry>();

/** How long `overbridge cleanup` trusts an open or empty PR read an earlier run saved, so a scan right after another costs git reads only. */
export const CLEANUP_FACT_TTL_MS = 120_000;

/** An immutable read nobody has asked for in this long is dropped when the file is saved, so it cannot grow without bound. */
export const IMMUTABLE_MAX_AGE_MS = 30 * 24 * 3600_000;

const factsFile = () => join(metaDir(), "cleanup-facts.json");

/** The PR reads a previous `overbridge cleanup` saved; a missing or unreadable file is an empty cache. */
export function loadFacts(file: string = factsFile()): Map<string, PrFactEntry> {
  const store = new Map<string, PrFactEntry>();

  try {
    const saved = parseJson(readFileSync(file, "utf8"));

    for (const [key, v] of isJsonObject(saved) ? Object.entries(saved) : []) {
      const at = isJsonObject(v) ? numberField(v, "at") : undefined;
      const stdout = isJsonObject(v) ? stringField(v, "stdout") : undefined;

      if (at === undefined || stdout === undefined) continue;
      const entry: PrFactEntry = { at, stdout, immutable: isJsonObject(v) && v.immutable === true };

      if (isJsonObject(v) && v.failed === true) entry.failed = true;
      store.set(key, entry);
    }
  } catch {
    // no cache yet, or a damaged one: read everything again
  }

  return store;
}

/** Save the reads that can still be reused (merged ones for `IMMUTABLE_MAX_AGE_MS`, the rest until their TTL runs out). */
export function saveFacts(store: Map<string, PrFactEntry>, now: number = Date.now(), file: string = factsFile()) {
  const live = Object.fromEntries([...store].filter(([, v]) => now - v.at < (v.immutable ? IMMUTABLE_MAX_AGE_MS : CLEANUP_FACT_TTL_MS)));

  try {
    writeJsonAtomic(file, live);
  } catch (e) {
    log(`could not save ${file}: ${errorMessage(e)}`);
  }
}

export const defaultDeps = (exec: Exec = cachedExec((cmd, cwd) => run(cmd, { cwd }))): GatherDeps => ({
  exec,
  provider: (repo, wt) => {
    try {
      const pm = loadRepoConfig(wt, repo).projectManagement;

      // the provider's own `gh` reads (an item's status) go through `exec`, so they are cached and can be overlapped
      return pm ? providerFor(pm, wt, (cmd, o) => exec(cmd, o?.cwd ?? wt)) : undefined;
    } catch {
      return undefined;
    }
  },
  defaultRef: (repo) => `origin/${git.defaultBranch(getRepo(repo))}`,
  agent: (ws) => readAgentState(ws),
  openProposals: (ws) => openProposals(metaDir(), ws),
  stacked: (repo, branch) => {
    try {
      return (stackOf(localStacks(repo), branch)?.layers.length ?? 0) > 1;
    } catch {
      return false;
    }
  },
  strayFiles: (ws, repos) => strayFiles(wsDir(ws), repos),
});

const PR_SEARCH_LIMIT = 30;

/** The REST pulls endpoints of the repo `gh` finds in the working directory. They draw on the core budget, not GraphQL's. */
const PULLS = "repos/{owner}/{repo}/pulls";

interface RawPr {
  number?: number | undefined;
  state?: PrState | undefined;
  headRefName?: string | undefined;
  url?: string | undefined;
  title?: string | undefined;
}

/** REST says `closed` for a merged PR too; only `merged_at` tells them apart. */
function restState(value: JsonObject): PrState | undefined {
  if (value.merged_at) {
    return PrState.Merged;
  }

  const state = stringField(value, "state");

  if (state === "open") {
    return PrState.Open;
  }

  return state === "closed" ? PrState.Closed : undefined;
}

/** The fields of a parsed REST pull; a field of the wrong type reads as absent. */
function rawPr(value: JsonValue | undefined): RawPr {
  if (!isJsonObject(value)) {
    return {};
  }

  const head = value.head;

  return {
    number: numberField(value, "number"),
    state: restState(value),
    headRefName: isJsonObject(head) ? stringField(head, "ref") : undefined,
    url: stringField(value, "html_url"),
    title: stringField(value, "title"),
  };
}

function prFact(raw: RawPr, provider: Provider | undefined): PrFact | undefined {
  const state = raw.state;

  if (raw.number === undefined || !state) {
    return undefined;
  }

  const branch = raw.headRefName ?? "";
  const item = provider?.idFromBranch(branch) ?? provider?.idFromBranch(raw.title ?? "");

  const fact: PrFact = { number: raw.number, state, branch, url: raw.url ?? "" };

  if (item) fact.item = item;

  return fact;
}

/** Parsed `gh` output; text that is not JSON reads as absent. */
const parse = (json: string): JsonValue | undefined => {
  try {
    return parseJson(json);
  } catch {
    return undefined;
  }
};

/** A read's value plus what went wrong getting it. */
interface Read<T> {
  value: T;
  problems: string[];
}

const read = <T>(value: T, ...problems: string[]): Read<T> => ({ value, problems });

/** PR number `n`; a PR that can't be read is a problem. */
function readPrNumber(n: number, wt: string, deps: GatherDeps, provider: Provider | undefined): Read<PrFact | undefined> {
  const r = deps.exec(["gh", "api", `${PULLS}/${n}`], wt);
  const pr = r.ok ? prFact(rawPr(parse(r.stdout)), provider) : undefined;

  return pr ? read(pr) : read(pr, `PR #${n} could not be read: ${r.stderr || "gh printed nothing usable"}`);
}

/** The PR from `branch`, an open one first. REST answers `[]` for a branch with no PR, so any other reply is a problem. */
function readBranchPr(branch: string, wt: string, deps: GatherDeps, provider: Provider | undefined): Read<PrFact | undefined> {
  const r = deps.exec(["gh", "api", `${PULLS}?head={owner}:${encodeURIComponent(branch)}&state=all`], wt);
  const listed = r.ok ? parse(r.stdout) : undefined;

  if (!Array.isArray(listed)) {
    return read(undefined, `PRs from ${branch} could not be read: ${r.stderr || "gh printed nothing usable"}`);
  }

  const prs = listed.flatMap((raw) => prFact(rawPr(raw), provider) ?? []);

  return read(prs.find((pr) => pr.state === PrState.Open) ?? prs[0]);
}

/** The PR `selector` (a number or a branch) names. */
const readPr = (selector: string, wt: string, deps: GatherDeps, provider: Provider | undefined): Read<PrFact | undefined> =>
  /^\d+$/.test(selector) ? readPrNumber(Number(selector), wt, deps, provider) : readBranchPr(selector, wt, deps, provider);

/** Every PR whose branch or title names item `id`, whatever branch it came from. */
function readItemPrs(id: string, wt: string, deps: GatherDeps, provider: Provider): Read<PrFact[]> {
  const query = `repo:{owner}/{repo}+is:pr+${encodeURIComponent(id)}`;
  const r = deps.exec(["gh", "api", `search/issues?q=${query}&per_page=${PR_SEARCH_LIMIT}`], wt);
  const found = r.ok ? parse(r.stdout) : undefined;
  const items = isJsonObject(found) ? found.items : undefined;

  if (!Array.isArray(items)) {
    return read([], `PRs for ${id} could not be listed: ${r.stderr || "the search reply had no items"}`);
  }

  // Search hits carry no head branch, so each PR is read on its own. A failed read of a hit whose title does not name the
  // item is dropped: it is most likely a PR that only mentions the id.
  const hits = items.flatMap((item) => (isJsonObject(item) ? [{ n: numberField(item, "number"), title: stringField(item, "title") ?? "" }] : []));
  const prs = hits.flatMap(({ n, title }) => (n === undefined ? [] : [{ pr: readPrNumber(n, wt, deps, provider), named: new RegExp(`\\b${escapeRegex(id)}\\b`).test(title) }]));

  return read(
    prs.flatMap(({ pr }) => (pr.value?.item === id ? [pr.value] : [])),
    ...prs.flatMap(({ pr, named }) => (named ? pr.problems : [])),
  );
}

/** Whether commit `sha` is part of a merged PR: a squash merge leaves the branch's commits on no remote branch. */
function inMergedPr(sha: string, wt: string, deps: GatherDeps): boolean {
  const r = deps.exec(["gh", "api", `repos/{owner}/{repo}/commits/${sha}/pulls`], wt);

  const pulls = r.ok ? parse(r.stdout) : undefined;

  return Array.isArray(pulls) && pulls.some((pr) => isJsonObject(pr) && !!pr.merged_at);
}

const escapeRegex = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Stash entries made on `branch`. Stashes belong to the bare repo, so every worktree lists them all. */
function stashesOn(branch: string | undefined, wt: string, deps: GatherDeps): number {
  if (!branch) {
    return 0;
  }

  const made = new RegExp(`^(?:WIP on|On) ${escapeRegex(branch)}:`);

  return deps
    .exec(["git", "-C", wt, "stash", "list", "--format=%gs"], wt)
    .stdout.split("\n")
    .filter((line) => made.test(line)).length;
}

/** The local commit facts of one worktree. A git failure reads as unpushed work. */
function commitFacts(repo: string, wt: string, deps: GatherDeps): Read<Pick<RepoFacts, "head" | "sha" | "dirty" | "ahead" | "unpushed">> {
  const gitIn = (args: string[]) => deps.exec(["git", "-C", wt, ...args], wt);
  const head = gitIn(["branch", "--show-current"]).stdout || undefined;
  const status = gitIn(["status", "--porcelain"]);
  const aheadRun = gitIn(["rev-list", "--count", `${deps.defaultRef(repo)}..HEAD`]);
  const offRemote = gitIn(["rev-list", "--count", "HEAD", "--not", "--remotes"]);
  const dirty = !status.ok || status.stdout !== "";
  const sha = gitIn(["rev-parse", "HEAD"]).stdout;
  const base: Pick<RepoFacts, "head" | "sha" | "dirty"> = { dirty };

  if (head) base.head = head;

  if (sha) base.sha = sha;


  if (!status.ok || !aheadRun.ok || !offRemote.ok || !/^\d+$/.test(aheadRun.stdout)) {
    return read({ ...base, ahead: 1, unpushed: true }, `${repo}: git could not read the worktree at ${wt}`);
  }

  const unpushed = offRemote.stdout !== "0" && !inMergedPr(sha, wt, deps);

  return read({ ...base, ahead: Number(aheadRun.stdout), unpushed });
}

function repoFacts(repo: string, wt: string, claim: Claim, itemId: string | undefined, provider: Provider | undefined, deps: GatherDeps): Read<RepoFacts> {
  const commits = commitFacts(repo, wt, deps);
  const selector = claim.pr !== undefined ? String(claim.pr) : claim.branch;
  const pr = selector ? readPr(selector, wt, deps, provider) : read(undefined);
  const searched = itemId && provider && pr.value?.state !== PrState.Merged ? readItemPrs(itemId, wt, deps, provider) : read([]);

  const facts: RepoFacts = {
    repo,
    ...commits.value,
    task: claim.branch?.startsWith(TASK_BRANCH_PREFIX) === true,
    stacked: deps.stacked(repo, claim.branch),
    stashes: stashesOn(commits.value.head ?? claim.branch, wt, deps),
    itemPrs: searched.value.filter((found) => found.number !== pr.value?.number),
  };

  if (claim.branch) facts.claim = claim.branch;

  if (pr.value) facts.pr = pr.value;

  return read(facts, ...commits.problems, ...pr.problems, ...searched.problems);
}

/** The item a workspace name stands for: the id the provider would name this workspace after. */
export function namedItem(ws: string, repo: string, provider: Provider): string | undefined {
  const candidates = [provider.idFromBranch(ws), /(\d+)$/.exec(ws)?.[1]].flatMap((id) => id ?? []);

  return candidates.find((id) => {
    try {
      return provider.workspaceName(id, repo) === ws;
    } catch {
      return false;
    }
  });
}

/** What the scan needs to find a workspace's worktrees: its repos and their claims. */
export interface Target {
  ws: string;
  orphan: boolean;
  repos: { repo: string; wt: string; claim: Claim }[];
  /** The agent's cleanup mark from state. */
  mark?: CleanupMark;
}

/** Read everything `classify` needs about one workspace or orphan folder. */
export function gatherFacts(target: Target, deps: GatherDeps): WorkspaceFacts {
  const { ws, orphan } = target;

  const withProvider = target.repos.flatMap((r) => {
    const provider = deps.provider(r.repo, r.wt);

    return provider ? [{ ...r, provider }] : [];
  });

  const first = withProvider[0];
  const provider = first?.provider;
  const claimed = withProvider.find((r) => r.claim.branch);
  const itemId = claimed?.claim.branch ? claimed.provider.idFromBranch(claimed.claim.branch) : undefined;
  const namedId = first ? namedItem(ws, first.repo, first.provider) : undefined;

  const fact = (id: string | undefined): ItemFact | undefined => {
    if (!id || !provider) {
      return undefined;
    }

    const status = provider.status(id);

    return status ? { id, status } : { id };
  };

  const item = fact(itemId);
  const named = namedId === itemId ? item : fact(namedId);
  const repos = target.repos.map((r) => repoFacts(r.repo, r.wt, r.claim, itemId ?? namedId, deps.provider(r.repo, r.wt), deps));
  const agent = orphan ? undefined : deps.agent(ws);

  const facts: WorkspaceFacts = {
    ws,
    orphan,
    repos: repos.map((r) => r.value),
    agentAtRest: AT_REST.has(agent),
    strayFiles: deps.strayFiles(ws, target.repos.map((r) => basename(r.wt))),
    problems: repos.flatMap((r) => r.problems),
  };

  const proposals = orphan ? 0 : (deps.openProposals?.(ws) ?? 0);

  if (proposals) facts.openProposals = proposals;

  if (item) facts.item = item;

  if (target.mark) facts.mark = target.mark;

  if (named) facts.named = named;

  if (agent) facts.agent = agent;

  return facts;
}

/** Every workspace in state that is not an orchestration tab or already being removed, then every orphan folder. */
export function targets(state: State): Target[] {
  const tracked = Object.entries(state.workspaces)
    .filter(([ws, w]) => !isOrchestrationTab(ws) && !isRemoving(w) && !isAdmin(w))
    .sort(([a], [b]) => naturalSort(a, b))
    .map(([ws, w]): Target => {
      const target: Target = { ws, orphan: false, repos: Object.entries(w.repos).map(([repo, claim]) => ({ repo, wt: worktreePath(ws, repo), claim })) };

      if (w.cleanup) target.mark = w.cleanup;

      return target;
    });

  const orphans = orphanNames(state).map((ws): Target => ({ ws, orphan: true, repos: worktreesIn(ws).map((w) => ({ repo: w.repo, wt: w.path, claim: {} })) }));

  return [...tracked, ...orphans];
}

/** A workspace whose facts could not be read is kept, with the reason. */
const unreadable = (target: Target, error: Error | string): Finding => ({
  ws: target.ws,
  orphan: target.orphan,
  repos: [],
  agentAtRest: false,
  strayFiles: [],
  problems: [errorMessage(error)],
  verdict: CleanupVerdict.Keep,
  reason: CleanupReason.Unreadable,
  blockers: [],
  summary: `could not be read: ${errorMessage(error)}`,
});

/** One finding per workspace and orphan. Each is read in its own guard, so one bad workspace never hides the rest. */
export function scan(deps: GatherDeps = defaultDeps(), state: State = readState()): Finding[] {
  return targets(state).map((target) => {
    try {
      return classify(gatherFacts(target, deps));
    } catch (e) {
      return unreadable(target, e instanceof Error ? e : String(e));
    }
  });
}

/** Whether `--no-fetch` was passed: the scan then trusts the remote refs already on disk. */
export const Fetch = { Yes: "yes", No: "no" } as const;

export type Fetch = (typeof Fetch)[keyof typeof Fetch];

export const Format = { Table: "table", Json: "json" } as const;

export type Format = (typeof Format)[keyof typeof Format];

/** `overbridge cleanup [--json] [--no-fetch]`: print every finding. Nothing is removed. */
export async function cleanup(format: Format, fetch: Fetch) {
  if (fetch === Fetch.Yes) {
    Object.values(loadRepos())
      .filter((spec) => existsSync(barePath(spec.name)))
      .forEach((spec) => {
        try {
          git.fetch(spec);
        } catch (e) {
          log(`${spec.name}: fetch failed, using the refs on disk: ${errorMessage(e)}`);
        }
      });
  }

  const facts = loadFacts();
  const state = readState();

  const { result: findings, rounds, fetched, unanswered } = await scanInRounds({
    scan: (exec) => scan(defaultDeps(exec), state),
    cache: (inner) => cachedExec(inner, Date.now, facts, CLEANUP_FACT_TTL_MS),
    sync: (cmd, cwd) => run(cmd, { cwd }),
    async: (cmd, cwd) => runAsync(cmd, { cwd }),
  });

  saveFacts(facts);
  log(`cleanup: ${findings.length} findings, ${fetched} reads over ${rounds} passes`);

  if (unanswered > 0) log(`cleanup: stopped after ${rounds} passes with ${unanswered} reads unanswered; their workspaces are kept`);

  if (format === Format.Json) {
    console.log(JSON.stringify(findings, null, 2));

    return;
  }

  table(
    ["ws", "verdict", "reason", "blockers", ""],
    findings.map((f) => [f.orphan ? `${f.ws} (orphan)` : f.ws, f.verdict, f.reason, [...new Set(f.blockers.map((b) => b.kind))].join(","), f.summary]),
  );
  findings.flatMap((f) => f.problems.map((p) => `${f.ws}: ${p}`)).forEach(log);
}
