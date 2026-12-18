import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, type JsonObject, objectField, parseJson, stringField } from "./json";
import { greenOf, readGreens } from "./pr-green";
import { agentOf, readState, type State } from "./state";
import { metaDir, worktreePath } from "./paths";
import { slugOfDir } from "./repo-slug";
import { type PrStatus, readTopCache, type TopCache } from "./top";
import { run, type RunResult } from "./util";

/**
 * What each workspace worked on: the repos and branches it claimed, their PRs (number, url, stack layer, state, merged
 * time) and the work items. The export joins tokens and time to these. Claims go when a workspace is removed, so the
 * links are kept in `<meta>/links/<ws>.json`, refreshed by every export and when the workspace is removed, and merged
 * with what an earlier snapshot saw (a re-bound workspace keeps the PRs it left).
 */

type PrState = "open" | "draft" | "merged" | "closed" | "unknown";

export interface PrLink {
  number: number;
  url?: string;
  state?: PrState;
  /** ISO time the PR merged. */
  mergedAt?: string;
  createdAt?: string;
  /** Position in a gh-stack stack, 1-based from the bottom. */
  layer?: { n: number; of: number };
  /** The stack's PR numbers, bottom first; absent when unstacked. */
  stack?: number[];
  /**
   * The PR's lifecycle, read from GitHub once when it is exported or its workspace is removed (never polled). All ISO times.
   * `readyAt`: when it left draft (or was opened ready); `firstGreenAt`: when its CI first went green;
   * `firstReviewAt`: the first review by someone other than its author; `approvedAt`: the first approval;
   * `firstCommitAt`: its first commit.
   */
  readyAt?: string;
  firstGreenAt?: string;
  firstReviewAt?: string;
  approvedAt?: string;
  firstCommitAt?: string;
  /** Commits on the branch, and those committed after the PR was opened (the first push, to within the time between pushing and opening). */
  commits?: number;
  commitsAfterOpen?: number;
  /** Epoch ms the lifecycle was read; a merged PR with this is never read again. */
  lifecycleAt?: number;
}

export interface RepoLink {
  /** The repo's name in overbridge. */
  repo: string;
  /** `owner/name` of its GitHub remote, when it has one. */
  slug?: string;
  branch?: string;
  /** The PR the workspace's claim names. */
  claimedPr?: number;
  prs: PrLink[];
  /** What the claim was moved from by a re-bind. */
  reboundFrom?: { branch: string; pr?: number };
}

interface ItemLink {
  id: string;
  provider: "github" | "jira" | "unknown";
  title?: string;
  url?: string;
}

export interface WorkspaceLinks {
  /** Version of this record's shape. */
  v: 1;
  ws: string;
  /** Epoch ms the links were read. */
  observedAt: number;
  /** ISO time the workspace was created. */
  created?: string;
  agent: string;
  repos: RepoLink[];
  items: ItemLink[];
}

/** A Jira key looks like `ABC-123`; anything else an item id can be (`owner/repo#12`) is a GitHub issue. */
const providerOf = (id: string): ItemLink["provider"] => (/^[A-Z][A-Z0-9_]+-\d+$/.test(id) ? "jira" : /^[^\s#]+\/[^\s#]+#\d+$|^#?\d+$/.test(id) ? "github" : "unknown");

/** Where each workspace's links snapshot is kept. */
export const linksDir = () => join(metaDir(), "links");

const safe = (ws: string) => ws.replace(/[^\w@.-]/g, "_");

const linksFile = (ws: string, dir = linksDir()) => join(dir, `${safe(ws)}.json`);

/** Where links come from; each reader is injectable so tests need no state, git or `gh`. */
export interface LinkSources {
  state: () => State;
  topCache: (ws: string) => TopCache;
  slug: (dir: string) => string | undefined;
  /** Run a command; `gh pr view` goes through it. Undefined skips the lookup. */
  run?: ((cmd: string[]) => RunResult) | undefined;
  previous: (ws: string) => WorkspaceLinks | undefined;
  /** When each PR's CI first went green, by `owner/name#number` (`readGreens`). */
  greens?: () => Record<string, string>;
}

const PR_FIELDS = "mergedAt,createdAt,url,state,isDraft,author,reviews,commits,statusCheckRollup";

const prState = (state: string | undefined, draft: boolean | undefined): PrState =>
  state === "MERGED" ? "merged" : state === "CLOSED" ? "closed" : state === "OPEN" ? (draft ? "draft" : "open") : "unknown";

/** The objects in a list field of a `gh pr view` reply. */
const list = (raw: JsonObject, key: string): JsonObject[] => (Array.isArray(raw[key]) ? raw[key].filter(isJsonObject) : []);

const earliest = (times: readonly (string | undefined)[]): string | undefined =>
  times.filter((t): t is string => !!t && !Number.isNaN(Date.parse(t))).sort((x, y) => Date.parse(x) - Date.parse(y))[0];

const latest = (times: readonly (string | undefined)[]): string | undefined =>
  times.filter((t): t is string => !!t && !Number.isNaN(Date.parse(t))).sort((x, y) => Date.parse(y) - Date.parse(x))[0];

/** When the newest check finished, if every check on the head commit passed; undefined while any is pending, failed or there are none. */
function rollupGreenAt(checks: readonly JsonObject[]): string | undefined {
  if (!checks.length) return undefined;
  const ok = new Set(["SUCCESS", "NEUTRAL", "SKIPPED"]);
  const outcomes = checks.map((c) => (stringField(c, "conclusion") || stringField(c, "state") || "").toUpperCase());

  if (!outcomes.every((o) => ok.has(o)) || !outcomes.includes("SUCCESS")) return undefined;

  return latest(checks.map((c) => stringField(c, "completedAt")));
}

/**
 * The lifecycle facts in a `gh pr view --json createdAt,isDraft,author,reviews,commits,statusCheckRollup` reply.
 * `readyEvents` are the times of the PR's ready-for-review events, undefined when they could not be read.
 */
export function lifecycleOf(raw: JsonObject, readyEvents: readonly string[] | undefined): Partial<PrLink> {
  const out: Partial<PrLink> = {};
  const createdAt = stringField(raw, "createdAt") || undefined;
  const author = objectField(raw, "author");
  const self = author ? stringField(author, "login") : undefined;
  const reviews = list(raw, "reviews").filter((r) => stringField(r, "state") !== "PENDING" && !(self && stringField(objectField(r, "author") ?? {}, "login") === self));
  const commits = list(raw, "commits").map((c) => stringField(c, "committedDate"));
  const ready = readyEvents === undefined ? undefined : earliest(readyEvents) ?? (raw.isDraft === true ? undefined : createdAt);
  const firstReviewAt = earliest(reviews.map((r) => stringField(r, "submittedAt")));
  const approvedAt = earliest(reviews.filter((r) => stringField(r, "state") === "APPROVED").map((r) => stringField(r, "submittedAt")));
  const firstCommitAt = earliest(commits);
  const green = rollupGreenAt(list(raw, "statusCheckRollup"));

  if (ready) out.readyAt = ready;

  if (firstReviewAt) out.firstReviewAt = firstReviewAt;

  if (approvedAt) out.approvedAt = approvedAt;

  if (firstCommitAt) out.firstCommitAt = firstCommitAt;

  if (green) out.firstGreenAt = green;

  if (commits.length) {
    out.commits = commits.length;
    const opened = createdAt ? Date.parse(createdAt) : Number.NaN;

    if (!Number.isNaN(opened)) out.commitsAfterOpen = commits.filter((c) => c && Date.parse(c) > opened).length;
  }

  return out;
}

/** The times a PR was marked ready for review, from the issue events API (one REST call). Undefined when the call failed. */
function readyEvents(number: number, slug: string, exec: (cmd: string[]) => RunResult): string[] | undefined {
  const r = exec(["gh", "api", `repos/${slug}/issues/${number}/events`, "--paginate", "--jq", '.[] | select(.event=="ready_for_review") | .created_at']);

  return r.ok ? r.stdout.split("\n").map((l) => l.trim()).filter(Boolean) : undefined;
}

/** Fill a PR's url, state, merge time and lifecycle from `gh pr view`. A failed lookup leaves it as it was. */
function enrich(pr: PrLink, slug: string, exec: (cmd: string[]) => RunResult, greens: Record<string, string>, now: number): PrLink {
  const r = exec(["gh", "pr", "view", String(pr.number), "-R", slug, "--json", PR_FIELDS]);

  if (!r.ok) return pr;
  let raw;

  try {
    raw = parseJson(r.stdout);
  } catch {
    return pr;
  }

  if (!isJsonObject(raw)) return pr;
  const out = { ...pr };
  const text = (k: string) => stringField(raw, k) || undefined;

  out.url = text("url") ?? out.url;
  out.createdAt = text("createdAt") ?? out.createdAt;
  const mergedAt = text("mergedAt");

  if (mergedAt) out.mergedAt = mergedAt;
  out.state = prState(text("state"), raw.isDraft === true);
  const events = readyEvents(pr.number, slug, exec);
  const found = lifecycleOf(raw, events);
  // the first green the server noted wins when it is earlier: the head may have been green before a later push
  const noted = greenOf(greens, slug, pr.number);
  const green = earliest([out.firstGreenAt, noted, found.firstGreenAt]);
  // a failed events read keeps what was known and is tried again next time
  Object.assign(out, found, { readyAt: found.readyAt ?? out.readyAt });

  if (green) out.firstGreenAt = green;

  if (events) out.lifecycleAt = now;

  return out;
}

const STATUS_STATE = { merged: "merged", closed: "closed", blocked: "draft", mergeable: "open", failing: "open", conflict: "open", pending: "open", unknown: "unknown" } satisfies Record<PrStatus, PrState>;

/** The PRs of a repo's claim from the top panel's cache, which knows urls, states and stack layers. */
function cachePrs(cache: TopCache, repo: string): PrLink[] {
  return cache.links.flatMap((l) => {
    if (!l.pr || l.pr.repo !== repo) return [];
    const pr: PrLink = { number: l.pr.number, state: l.status ? STATUS_STATE[l.status] : "unknown" };

    if (l.url) pr.url = l.url;

    if (l.pr.draft && pr.state === "open") pr.state = "draft";

    if (l.pr.layer) pr.layer = l.pr.layer;

    if (l.pr.stack.length) pr.stack = l.pr.stack;

    return [pr];
  });
}

const byNumber = (list: PrLink[]): PrLink[] => [...new Map(list.map((p) => [p.number, p] as const)).values()].sort((a, b) => a.number - b.number);

/** A later sighting of a PR wins, but keeps what an earlier one knew and this one does not (a merge time stays). */
const mergePr = (old: PrLink | undefined, now: PrLink): PrLink => ({ ...old, ...now });

/** A PR no `gh` lookup is made for still gets the first-green time the server noted. */
function withNoted(pr: PrLink, slug: string | undefined, greens: Record<string, string>): PrLink {
  const noted = slug ? greenOf(greens, slug, pr.number) : undefined;

  return noted && !pr.firstGreenAt ? { ...pr, firstGreenAt: noted } : pr;
}

type Claim = State["workspaces"][string]["repos"][string];

/** The link of one claimed repo: its previous link and the cache's PRs merged under the claim. */
function claimLink(repo: string, claim: Claim, prev: RepoLink | undefined, slug: string | undefined, cache: TopCache): RepoLink {
  const prs = new Map((prev?.prs ?? []).map((p) => [p.number, p] as const));

  const claimed: PrLink[] = claim.pr === undefined ? [] : [{ number: claim.pr }];

  for (const p of [...cachePrs(cache, repo), ...claimed]) prs.set(p.number, mergePr(prs.get(p.number), p));

  // the claim's own PR is merged once the cache says every claimed branch merged
  if (claim.pr !== undefined && cache.merged?.[repo] !== undefined && cache.branches?.[repo] === claim.branch) prs.set(claim.pr, mergePr(prs.get(claim.pr), { number: claim.pr, state: "merged" }));
  const link: RepoLink = { repo, prs: [...prs.values()] };

  if (slug) link.slug = slug;

  if (claim.branch) link.branch = claim.branch;

  if (claim.pr !== undefined) link.claimedPr = claim.pr;

  if (claim.reboundFrom) link.reboundFrom = claim.reboundFrom;

  return link;
}

/** Whether a PR's lifecycle still needs reading from GitHub. */
const needsLifecycle = (p: PrLink): boolean => (p.state !== "merged" || !p.mergedAt || p.lifecycleAt === undefined) && p.state !== "closed";

/** A repo link with each PR's lifecycle read (or its noted first-green time) and the PRs sorted. */
function refreshRepo(r: RepoLink, src: LinkSources, greens: Record<string, string>, now: number): RepoLink {
  const exec = src.run;
  const prs = r.prs.map((p) => (exec && r.slug && needsLifecycle(p) ? enrich(p, r.slug, exec, greens, now) : withNoted(p, r.slug, greens)));

  return { ...r, prs: byNumber(prs) };
}

/** The work items the cache links, merged over the previous snapshot's. */
function mergeItems(old: WorkspaceLinks | undefined, cache: TopCache): ItemLink[] {
  const items = new Map((old?.items ?? []).map((i) => [i.id, i] as const));

  for (const l of cache.links) {
    if (!l.item) continue;
    const item: ItemLink = { id: l.item.id, provider: providerOf(l.item.id), url: l.url };

    if (l.item.title) item.title = l.item.title;
    items.set(item.id, { ...items.get(item.id), ...item });
  }

  return [...items.values()];
}

/** The links of `ws` now, merged over its previous snapshot. */
export function readLinks(ws: string, src: LinkSources, now = Date.now()): WorkspaceLinks {
  // a removed workspace has no state: its snapshot is all there is
  const state = src.state().workspaces[ws];
  const cache = src.topCache(ws);
  const old = src.previous(ws);
  const repos = new Map<string, RepoLink>(old?.repos.map((r) => [r.repo, r] as const));

  for (const [repo, claim] of Object.entries(state?.repos ?? {})) {
    const prev = repos.get(repo);
    const slug = src.slug(worktreePath(ws, repo)) ?? prev?.slug;

    repos.set(repo, claimLink(repo, claim, prev, slug, cache));
  }

  const greens = src.greens?.() ?? {};
  const full = [...repos.values()].map((r) => refreshRepo(r, src, greens, now));
  const links: WorkspaceLinks = { v: 1, ws, observedAt: now, agent: agentOf(state), repos: full, items: mergeItems(old, cache) };
  const created = state?.created ?? old?.created;

  if (created) links.created = created;

  return links;
}

/** Whether a parsed snapshot has the fields `readLinks` merges. */
const isLinks = (raw: ReturnType<typeof parseJson>): raw is ReturnType<typeof parseJson> & WorkspaceLinks => isJsonObject(raw) && raw.v === 1 && Array.isArray(raw.repos) && Array.isArray(raw.items);

export function readSnapshot(ws: string, dir = linksDir()): WorkspaceLinks | undefined {
  try {
    const raw = parseJson(readFileSync(linksFile(ws, dir), "utf8"));

    return isLinks(raw) ? raw : undefined;
  } catch {
    return undefined;
  }
}

function writeSnapshot(links: WorkspaceLinks, dir = linksDir()) {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const file = linksFile(links.ws, dir);
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(links), { mode: 0o600 });
  renameSync(tmp, file);
}

export const defaultLinkSources = (dir = linksDir()): LinkSources => ({
  state: readState,
  topCache: readTopCache,
  slug: slugOfDir,
  run: (cmd) => run(cmd),
  previous: (ws) => readSnapshot(ws, dir),
  greens: () => readGreens(),
});

/** Read `ws`'s links and keep them. Best effort for callers that must not fail (a removal). */
export function snapshotLinks(ws: string, src: LinkSources = defaultLinkSources(), dir = linksDir(), now = Date.now()): WorkspaceLinks {
  const links = readLinks(ws, src, now);
  writeSnapshot(links, dir);

  return links;
}
