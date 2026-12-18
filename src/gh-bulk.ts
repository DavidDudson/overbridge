import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";
import type { PrView } from "./top";
import { isRunning } from "./ci-gate";

/**
 * `overbridge gh`: bulk, cached GitHub reads for agents. Any number of issues and PRs (mixed) come back from ONE GraphQL
 * call (`issueOrPullRequest` aliases), PR lists from one `search` or one `pullRequests(headRefName:)` alias per branch.
 * The server keeps every item it reads (`GhBulk`): immutable ones (merged PR, closed issue or PR) for good, the rest for a TTL
 * set by what is asked (meta vs live state), stale-while-revalidate for meta, a forced read with `fresh`. Pure: `gh`, the
 * clock and the rate-limit pause are injected.
 */

export const ItemKind = { Issue: "issue", Pr: "pr" } as const;

export type ItemKind = (typeof ItemKind)[keyof typeof ItemKind];

export interface ItemComment {
  author?: string;
  at?: string;
  body: string;
}

/** Newest comments an issue read keeps; the cache holds them, so a hit must stay cheap. */
export const COMMENTS_KEPT = 10;

/** Cap on each kept comment's text, in characters. */
const COMMENT_MAX_CHARS = 2000;

/** One issue or PR as the bulk read reports it. Optional fields are absent when the kind has none or a seeded entry never held them. */
export interface GhItem {
  number: number;
  kind: ItemKind;
  /** `owner/name`. */
  repo: string;
  title: string;
  /** `OPEN`, `CLOSED` or (PRs) `MERGED`. */
  state: string;
  url: string;
  labels: string[];
  author?: string;
  updatedAt?: string;
  closedAt?: string;
  mergedAt?: string;
  body?: string;
  // PR only
  isDraft?: boolean;
  head?: string;
  base?: string;
  headSha?: string;
  mergeable?: string;
  mergeStateStatus?: string;
  reviewDecision?: string;
  /** The head commit's check rollup: `SUCCESS`, `FAILURE`, `ERROR`, `PENDING`, `EXPECTED`, or `NONE`. */
  checks?: string;
  /** Unresolved review threads. */
  unresolved?: number;
  /** Issues this PR closes. */
  closes?: number[];
  /** Issue only: PRs that close it. */
  closedBy?: { number: number; state: string }[];
  /** Issue only: the newest comments (at most `COMMENTS_KEPT`), oldest first, and how many the issue has. */
  comments?: ItemComment[];
  commentCount?: number;
  /** Whether this came from the full query (body, links and branch names are held); a seed from the claimed-PR batch is not. */
  complete: boolean;
}

/** An item is immutable once it is done: a merged PR, a closed issue or PR. */
export const isImmutable = (item: GhItem): boolean => item.state === "MERGED" || item.state === "CLOSED";

const LABELS = "labels(first:20){nodes{name}}";

const ISSUE_FIELDS = "number title state url closedAt updatedAt body author{login} repository{nameWithOwner} " + LABELS + " closedByPullRequestsReferences(first:10){nodes{number state}} comments(last:" + COMMENTS_KEPT + "){totalCount nodes{createdAt body author{login}}}";

const PR_FIELDS =
  "number title state url closedAt mergedAt updatedAt body isDraft headRefName baseRefName headRefOid mergeable mergeStateStatus reviewDecision author{login} repository{nameWithOwner} " +
  LABELS +
  " closingIssuesReferences(first:10){nodes{number}} reviewThreads(first:100){nodes{isResolved}} commits(last:1){nodes{commit{statusCheckRollup{state}}}}";

const PR_FRAGMENT_ONLY = "fragment P on PullRequest{" + PR_FIELDS + "}";
const FRAGMENTS = "fragment I on Issue{" + ISSUE_FIELDS + "} " + PR_FRAGMENT_ONLY;
const ANY = "__typename ...I ...P";
const COST = "rateLimit{cost remaining resetAt}";

/** Items per query: every one asks for a few small connections, so a larger set is paged. */
const ITEMS_PER_QUERY = 40;

/** One query for `numbers` of one repo: `i<n>: issueOrPullRequest(number:<n>)`. */
export function buildItemsQuery(numbers: readonly number[]): string {
  const aliases = numbers.map((n) => "i" + n + ":issueOrPullRequest(number:" + n + "){" + ANY + "}").join(" ");

  return "query($owner:String!,$name:String!){" + COST + " repository(owner:$owner,name:$name){" + aliases + "}} " + FRAGMENTS;
}

/** A branch name safe to put inside a GraphQL string. */
const SAFE_BRANCH = /^[\w./+-]+$/;

/** PRs whose head is each branch of one repo: `h<i>: pullRequests(headRefName:"b")`. */
export function buildHeadsQuery(heads: readonly string[], states: readonly string[], perHead: number): string {
  const st = states.length ? ",states:[" + states.join(",") + "]" : "";

  const aliases = heads
    .map((h, i) => {
      if (!SAFE_BRANCH.test(h)) throw new Error("branch name '" + h + "' has characters a query cannot carry");

      return "h" + i + ':pullRequests(headRefName:"' + h + '",first:' + perHead + st + ",orderBy:{field:CREATED_AT,direction:DESC}){nodes{...P}}";
    })
    .join(" ");

  // GitHub rejects a fragment no selection uses, so a heads query carries the PR fragment alone
  return "query($owner:String!,$name:String!){" + COST + " repository(owner:$owner,name:$name){" + aliases + "}} " + PR_FRAGMENT_ONLY;
}

/** One search (`q` is a variable): issues and PRs of any repo it names. */
export function buildSearchQuery(limit: number): string {
  return "query($q:String!){" + COST + " search(query:$q,type:ISSUE,first:" + limit + "){issueCount nodes{" + ANY + "}}} " + FRAGMENTS;
}

const nodesOf = (v: JsonValue | undefined): JsonObject[] => {
  const list = isJsonObject(v) ? v.nodes : undefined;

  return Array.isArray(list) ? list.filter(isJsonObject) : [];
};

/** Cap on a cached body: the compact outputs never show it and a hit must stay cheap. */
const BODY_MAX = 20_000;

function setField<K extends keyof GhItem>(item: GhItem, key: K, value: GhItem[K] | undefined): void {
  if (value !== undefined) item[key] = value;
}

function mapPrFields(item: GhItem, node: JsonObject): void {
  setField(item, "isDraft", node.isDraft === true || node.isDraft === false ? node.isDraft : undefined);
  setField(item, "head", stringField(node, "headRefName"));
  setField(item, "base", stringField(node, "baseRefName"));
  setField(item, "headSha", stringField(node, "headRefOid"));
  setField(item, "mergeable", stringField(node, "mergeable"));
  setField(item, "mergeStateStatus", stringField(node, "mergeStateStatus"));
  setField(item, "reviewDecision", stringField(node, "reviewDecision"));
  const commit = objectField(nodesOf(node.commits)[0] ?? {}, "commit");
  const rollup = commit ? objectField(commit, "statusCheckRollup") : undefined;
  item.checks = (rollup && stringField(rollup, "state")) || "NONE";
  item.unresolved = nodesOf(node.reviewThreads).filter((t) => t.isResolved !== true).length;
  item.closes = nodesOf(node.closingIssuesReferences).flatMap((n) => numberField(n, "number") ?? []);
}

function mapComment(c: JsonObject): ItemComment {
  const out: ItemComment = { body: (stringField(c, "body") ?? "").slice(0, COMMENT_MAX_CHARS) };
  const author = stringField(objectField(c, "author") ?? {}, "login");
  const at = stringField(c, "createdAt");

  if (author !== undefined) out.author = author;

  if (at !== undefined) out.at = at;

  return out;
}

function mapIssueFields(item: GhItem, node: JsonObject): void {
  item.closedBy = nodesOf(node.closedByPullRequestsReferences).flatMap((n) => {
    const num = numberField(n, "number");

    return num === undefined ? [] : [{ number: num, state: stringField(n, "state") ?? "" }];
  });

  const comments = objectField(node, "comments");

  if (comments) {
    item.commentCount = numberField(comments, "totalCount") ?? 0;
    item.comments = nodesOf(comments).map(mapComment);
  }
}

/** One reply node as an item. `repo` is the fallback when the node does not name its repository. */
export function mapItem(node: JsonObject, repo: string): GhItem | undefined {
  const number = numberField(node, "number");

  if (number === undefined) return undefined;
  const pr = stringField(node, "__typename") === "PullRequest" || node.headRefName !== undefined;

  const item: GhItem = {
    number,
    kind: pr ? ItemKind.Pr : ItemKind.Issue,
    repo: stringField(objectField(node, "repository") ?? {}, "nameWithOwner") ?? repo,
    title: stringField(node, "title") ?? "",
    state: stringField(node, "state") ?? "",
    url: stringField(node, "url") ?? "",
    labels: nodesOf(node.labels).flatMap((l) => stringField(l, "name") ?? []),
    complete: true,
  };

  setField(item, "author", stringField(objectField(node, "author") ?? {}, "login"));
  setField(item, "updatedAt", stringField(node, "updatedAt"));
  setField(item, "closedAt", stringField(node, "closedAt"));
  setField(item, "mergedAt", stringField(node, "mergedAt"));
  setField(item, "body", stringField(node, "body")?.slice(0, BODY_MAX));

  if (pr) mapPrFields(item, node);
  else mapIssueFields(item, node);

  return item;
}

export interface Parsed<T> {
  value: T;
  cost?: number;
  remaining?: number;
  resetAt?: string;
}

function dataOf(out: string) {
  let body: JsonValue;

  try {
    body = parseJson(out);
  } catch {
    throw new Error("GitHub reply was not JSON");
  }

  const root = isJsonObject(body) ? body : {};
  const errors = Array.isArray(root.errors) ? root.errors.filter(isJsonObject) : [];
  const data = objectField(root, "data");

  if (!data) throw new Error((errors[0] && stringField(errors[0], "message")) || "GitHub reply had no data");

  return { data, errors };
}

function rate(data: JsonObject): Pick<Parsed<never>, "cost" | "remaining" | "resetAt"> {
  const r = objectField(data, "rateLimit") ?? {};
  const out: Pick<Parsed<never>, "cost" | "remaining" | "resetAt"> = {};
  const cost = numberField(r, "cost");
  const remaining = numberField(r, "remaining");
  const resetAt = stringField(r, "resetAt");

  if (cost !== undefined) out.cost = cost;

  if (remaining !== undefined) out.remaining = remaining;

  if (resetAt !== undefined) out.resetAt = resetAt;

  return out;
}

/** The repository node of a reply; an error other than NOT_FOUND on an alias fails the call, so a transient fault is never cached as a missing item. */
function repoNode(out: string, alias: RegExp) {
  const { data, errors } = dataOf(out);
  const node = objectField(data, "repository");
  const failed = errors.find((e) => e.type !== "NOT_FOUND" && (!Array.isArray(e.path) || alias.test(String(e.path[1] ?? ""))));

  if (failed) throw new Error(stringField(failed, "message") ?? "GitHub error");

  if (!node) throw new Error((errors[0] && stringField(errors[0], "message")) || "GitHub reply had no repository");

  return { node, data };
}

/** Each of `numbers` as an item, or null when GitHub has no such issue or PR. */
export function parseItems(out: string, repo: string, numbers: readonly number[]): Parsed<Record<number, GhItem | null>> {
  const { node, data } = repoNode(out, /^i\d+$/);
  const value: Record<number, GhItem | null> = {};

  for (const n of numbers) {
    const raw = node["i" + n];
    value[n] = isJsonObject(raw) ? (mapItem(raw, repo) ?? null) : null;
  }

  return { value, ...rate(data) };
}

/** The PRs of each branch, in the order `heads` was given. */
export function parseHeads(out: string, repo: string, heads: readonly string[]): Parsed<Record<string, GhItem[]>> {
  const { node, data } = repoNode(out, /^h\d+$/);
  const value: Record<string, GhItem[]> = {};

  heads.forEach((h, i) => {
    value[h] = nodesOf(node["h" + i]).flatMap((n) => mapItem(n, repo) ?? []);
  });

  return { value, ...rate(data) };
}

export function parseSearch(out: string, fallbackRepo: string): Parsed<{ total: number; items: GhItem[] }> {
  const { data } = dataOf(out);
  const search = objectField(data, "search") ?? {};

  return { value: { total: numberField(search, "issueCount") ?? 0, items: nodesOf(search).flatMap((n) => mapItem(n, fallbackRepo) ?? []) }, ...rate(data) };
}

/** The search text for a PR list or item search: the repo, the kind and the user's words. */
export function searchText(o: { repo: string | undefined; kind: ItemKind | undefined; state: string | undefined; text: string | undefined }): string {
  const parts = [o.repo ? "repo:" + o.repo : "", o.kind === ItemKind.Pr ? "is:pr" : o.kind === ItemKind.Issue ? "is:issue" : "", o.state && o.state !== "all" ? "is:" + o.state : "", o.text ?? ""];

  return parts.filter(Boolean).join(" ");
}

// ---- rendering ----

/** Fields a caller may pick with `--fields`; every item has the first group, PRs the second. */
export const ITEM_FIELDS = ["number", "kind", "repo", "title", "state", "url", "labels", "author", "updatedAt", "closedAt", "mergedAt", "body"] as const;

export const PR_ONLY_FIELDS = ["isDraft", "head", "base", "headSha", "mergeable", "mergeStateStatus", "reviewDecision", "checks", "unresolved", "closes"] as const;

export const STATE_FIELDS = ["number", "kind", "title", "state", "url", "isDraft", "head", "headSha", "mergeable", "mergeStateStatus", "reviewDecision", "checks", "unresolved"] as const;

export const DEFAULT_FIELDS = ["number", "kind", "title", "state", "url", "labels", "closedAt"] as const;

/** Whether `item` can answer a read that wants `needs`: a seeded entry lacks the body, the links and the branch names. */
const answers = (item: GhItem, needs: { body?: boolean; links?: boolean }): boolean => item.complete || (!needs.body && !needs.links);

export function pick(item: GhItem, fields: readonly string[]): JsonObject {
  const out: JsonObject = {};
  const all: Record<string, JsonValue | undefined> = Object.fromEntries(Object.entries(item));

  for (const f of fields) {
    const v = all[f];

    if (v !== undefined) out[f] = v;
  }

  return out;
}

/** `2m`, `3h`, `4d`: an age for a line. */
export function ageText(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));

  if (s < 90) return s + "s";

  if (s < 5400) return Math.round(s / 60) + "m";

  return s < 172800 ? Math.round(s / 3600) + "h" : Math.round(s / 86400) + "d";
}

const stamp = (iso: string | undefined) => (iso ? iso.slice(0, 10) : "");

/** One line per item: `#12 issue CLOSED 2026-01-02 "title" [a,b] url`, a PR with its live state. */
export function itemLine(item: GhItem, o: { state?: boolean } = {}): string {
  const head = "#" + item.number + " " + item.kind + " " + item.state + (item.isDraft ? " draft" : "");
  const closed = item.closedAt ? " " + stamp(item.closedAt) : "";
  const labels = item.labels.length ? " [" + item.labels.join(",") + "]" : "";

  const live =
    item.kind === ItemKind.Pr && (o.state || item.state === "OPEN")
      ? " checks:" + (item.checks ?? "?") + " merge:" + (item.mergeable ?? "?") + "/" + (item.mergeStateStatus ?? "?") + " review:" + (item.reviewDecision ?? "NONE") + " threads:" + (item.unresolved ?? "?")
      : "";

  return head + closed + ' "' + item.title + '"' + labels + live + " " + item.url;
}

/** `linked` lines: what closes what. */
export function linkedLines(items: readonly (GhItem | null)[], asked: readonly number[]): string[] {
  return items.map((item, i) => {
    if (!item) return "#" + asked[i] + " not found";

    if (item.kind === ItemKind.Pr) return "#" + item.number + " pr closes " + (item.closes?.length ? item.closes.map((n) => "#" + n).join(" ") : "nothing");

    return "#" + item.number + " issue closed by " + (item.closedBy?.length ? item.closedBy.map((p) => "#" + p.number + " " + p.state).join(", ") : "no PR");
  });
}

// ---- policy ----

export interface GhBulkPolicy {
  /** How long an open item's meta (title, state, labels) is served without a read. */
  metaTtlMs: number;
  /** How long past the TTL a meta read may be served while a refetch runs. */
  metaStaleMs: number;
  /** Live PR state (checks, mergeability, threads) while something still moves: pending checks, mergeability unknown. */
  stateTtlMs: number;
  /** Live PR state once checks are done and mergeability is known. */
  stateSettledTtlMs: number;
  searchTtlMs: number;
  /** How long a number GitHub does not have is remembered. */
  missingTtlMs: number;
  /** 0: an immutable item is kept until evicted. */
  immutableTtlMs: number;
  /** Below this many GraphQL points left, only a miss is read: a stale entry is served as it is until the reset. */
  lowRemaining: number;
  maxEntries: number;
}

export const defaultPolicy = (): GhBulkPolicy => ({
  metaTtlMs: 10 * 60_000,
  metaStaleMs: 60 * 60_000,
  stateTtlMs: 20_000,
  stateSettledTtlMs: 2 * 60_000,
  searchTtlMs: 2 * 60_000,
  missingTtlMs: 60_000,
  immutableTtlMs: 0,
  lowRemaining: 300,
  maxEntries: 5000,
});

/** What a read needs: `meta` is the item's title, state and labels; `state` is a PR's live checks, mergeability and threads. */
export const Need = { Meta: "meta", State: "state" } as const;

export type Need = (typeof Need)[keyof typeof Need];

export interface Held {
  item: GhItem | null;
  at: number;
  /** A write the server knows of since: live state is stale, meta still serves. */
  dirty?: boolean;
}

/** How long `h` serves `need`: forever for an immutable item, else per the policy. */
export function ttlOf(h: Held, need: Need, p: GhBulkPolicy): number {
  if (h.item === null) return p.missingTtlMs;

  if (isImmutable(h.item)) return p.immutableTtlMs === 0 ? Infinity : p.immutableTtlMs;

  if (need === Need.Meta) return p.metaTtlMs;

  if (h.dirty) return 0;
  const i = h.item;
  const moving = i.kind === ItemKind.Pr && (i.checks === "PENDING" || i.checks === "EXPECTED" || i.mergeable === "UNKNOWN" || i.checks === undefined);

  return i.kind === ItemKind.Issue ? p.metaTtlMs : moving ? p.stateTtlMs : p.stateSettledTtlMs;
}

/** What the caller asks of a read. */
export interface ReadOptions {
  need: Need;
  /** Read live: ignore every TTL (a fetch that starts after the call). */
  fresh?: boolean;
  body?: boolean;
  links?: boolean;
  /** The caller's local commit per PR: an entry whose head differs is stale (a push GitHub has not been read since). */
  heads?: Readonly<Record<number, string>>;
}

export interface ItemRead {
  /** The item, or null when GitHub has none. */
  item: GhItem | null;
  /** 0 for a live read. */
  ageMs: number;
  source: "live" | "cache" | "stale";
}

export interface BulkReply {
  items: Record<number, ItemRead>;
  /** Why some data may be old or missing: a rate-limit pause or a failed read. */
  error?: string;
}

export type GhRun = (args: string[]) => Promise<{ stdout: string; stderr: string; code: number }>;

export interface GhBulkStats {
  /** GraphQL calls made. */
  calls: number;
  items: number;
  points: number;
  hits: number;
  stale: number;
  misses: number;
  seeded: number;
  entries: number;
  /** The last remaining-points figure GitHub reported. */
  remaining?: number;
  resetAt?: string;
}

export interface GhBulkOptions {
  run: GhRun;
  policy?: Partial<GhBulkPolicy>;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
  /** Calls that start together share one query. */
  windowMs?: number;
  /** Why `gh` is paused (a rate limit), or undefined. */
  paused?: () => string | undefined;
  /** Told the text of a failed call, so the shared gate can pause on a rate limit. */
  onLimited?: (text: string) => void;
}

const keyOf = (repo: string, n: number) => repo + "#" + n;

/**
 * The server's item store. `read` splits a request into hits, stale entries (served while one refetch runs) and misses; every
 * miss of a repo that starts within one window goes out as one query. Pure over injected `run`, `now` and `sleep`.
 */
export class GhBulk {
  private readonly held = new Map<string, Held>();
  private readonly pending = new Map<string, { numbers: Set<number>; flight: Promise<void> }>();
  private readonly counters = { calls: 0, items: 0, points: 0, hits: 0, stale: 0, misses: 0, seeded: 0 };
  private readonly policy: GhBulkPolicy;
  private readonly now: () => number;
  private readonly sleep: (ms: number) => Promise<void>;
  private readonly windowMs: number;
  private remaining: number | undefined;
  private resetAt: string | undefined;

  constructor(private readonly o: GhBulkOptions) {
    this.policy = { ...defaultPolicy(), ...o.policy };
    this.now = o.now ?? Date.now;
    this.sleep = o.sleep ?? ((ms) => Bun.sleep(ms));
    this.windowMs = o.windowMs ?? 100;
  }

  stats(): GhBulkStats {
    const s: GhBulkStats = { ...this.counters, entries: this.held.size };

    if (this.remaining !== undefined) s.remaining = this.remaining;

    if (this.resetAt !== undefined) s.resetAt = this.resetAt;

    return s;
  }

  peek(repo: string, n: number): Held | undefined {
    return this.held.get(keyOf(repo, n));
  }

  private put(repo: string, n: number, item: GhItem | null) {
    const k = keyOf(repo, n);
    this.held.delete(k);
    this.held.set(k, { item, at: this.now() });

    // the oldest-inserted entry goes first, but never an immutable one while a mutable one remains
    while (this.held.size > this.policy.maxEntries) {
      const victim = [...this.held.entries()].find(([, h]) => !h.item || !isImmutable(h.item)) ?? this.held.entries().next().value;

      if (!victim) break;
      this.held.delete(victim[0]);
    }
  }

  /** Note a PR view the claimed-PR batch already read, so a `pr-state` of it costs no call. Never replaces a newer or a complete entry's immutable state. */
  seed(repo: string, n: number, v: PrView | null | undefined): void {
    if (v === undefined || v === null) return;
    const item = seedItem(repo, n, v, this.held.get(keyOf(repo, n))?.item);
    this.counters.seeded++;
    this.put(repo, n, item);
  }

  /** Drop what a write may have changed: `numbers` are forgotten, and with none every open PR's live state is marked stale. */
  invalidate(repo: string, numbers?: readonly number[]): number {
    let n = 0;

    for (const [k, h] of this.held) {
      if (!k.startsWith(repo + "#")) continue;
      const num = Number(k.slice(repo.length + 1));

      if (numbers && numbers.length > 0) {
        if (numbers.includes(num)) {
          this.held.delete(k);
          n++;
        }
      } else if (h.item && h.item.kind === ItemKind.Pr && !isImmutable(h.item)) {
        h.dirty = true;
        n++;
      }
    }

    return n;
  }

  private usable(h: Held | undefined, r: ReadOptions, n: number, soft: boolean): "hit" | "stale" | "miss" {
    if (!h || r.fresh || (h.item && !answers(h.item, r))) return "miss";

    // a write the server knows of since: live state is read again, whatever its age
    if (staleLive(h, r)) return soft ? "stale" : "miss";
    const age = this.now() - h.at;
    const ttl = ttlOf(h, r.need, this.policy);
    const wrongHead = headMoved(h, r.heads?.[n]);

    if (age <= ttl && !wrongHead) return "hit";

    // low on points: keep serving what is held until the reset, a miss is the only read
    if (soft) return "stale";

    return r.need === Need.Meta && h.item !== null && age <= ttl + this.policy.metaStaleMs && !wrongHead ? "stale" : "miss";
  }

  /** Why reads are held back, or undefined. `hard`: a rate-limit pause, where nothing is read; else too few points are left, where only a miss is. */
  private hold(): { reason: string; hard: boolean } | undefined {
    const paused = this.o.paused?.();

    if (paused) return { reason: paused, hard: true };

    if (this.remaining !== undefined && this.remaining < this.policy.lowRemaining && this.resetAt && Date.parse(this.resetAt) > this.now()) {
      return { reason: "GitHub rate limit nearly spent (" + this.remaining + " points left until " + this.resetAt + "): serving the cache", hard: false };
    }

    return undefined;
  }

  /** Sort `uniq` into served answers, misses to wait for and stale entries to refresh in the background. */
  private classify(repo: string, uniq: readonly number[], r: ReadOptions, hold: { hard: boolean } | undefined) {
    const items: Record<number, ItemRead> = {};
    const wait: number[] = [];
    const background: number[] = [];

    for (const n of uniq) {
      const h = this.held.get(keyOf(repo, n));
      const verdict = this.usable(h, r, n, hold !== undefined);

      if (verdict === "miss" && hold !== undefined && h && !(h.item && !answers(h.item, r))) {
        // held back: whatever is held beats an error
        items[n] = { item: h.item, ageMs: this.now() - h.at, source: "stale" };
        this.counters.stale++;
      } else if (verdict === "miss" && hold?.hard) {
        // paused: nothing is read, and the reply says why
      } else if (verdict === "miss") {
        wait.push(n);
      } else if (h) {
        items[n] = { item: h.item, ageMs: this.now() - h.at, source: verdict === "hit" ? "cache" : "stale" };

        if (verdict === "hit") this.counters.hits++;
        else {
          this.counters.stale++;
          background.push(n);
        }
      }
    }

    return { items, wait, background };
  }

  /** Read `numbers` of `repo`. A held answer is served as it is; the rest is read in one query. */
  async read(repo: string, numbers: readonly number[], r: ReadOptions): Promise<BulkReply> {
    const uniq = [...new Set(numbers)];
    const hold = r.fresh ? undefined : this.hold();
    const { items, wait, background } = this.classify(repo, uniq, r, hold);

    let error: string | undefined = hold?.reason;

    if (wait.length > 0) {
      this.counters.misses += wait.length;

      try {
        await this.fetchItems(repo, wait);
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }

      for (const n of wait) {
        const h = this.held.get(keyOf(repo, n));

        if (h) items[n] = { item: h.item, ageMs: this.now() - h.at, source: "live" };
      }
    }

    if (background.length > 0 && hold === undefined) void this.fetchItems(repo, background).catch(() => undefined);

    return error ? { items, error } : { items };
  }

  /** The (cached) PRs of branches, or a search: one query each, held `searchTtlMs`. */
  private readonly lists = new Map<string, { at: number; value: unknown }>();

  async list<T>(key: string, fresh: boolean, load: () => Promise<{ value: T; items: GhItem[] }>): Promise<{ value: T; ageMs: number; error?: string }> {
    const held = this.lists.get(key);
    // SAFETY: a key names one kind of list, so the value held under it was stored by a load of the same `T`
    const heldValue = (): T => held!.value as T;
    const age = held ? this.now() - held.at : Infinity;
    const hold = fresh ? undefined : this.hold();

    if (held && !fresh && (age <= this.policy.searchTtlMs || hold)) {
      this.counters.hits++;

      return hold ? { value: heldValue(), ageMs: age, error: hold.reason } : { value: heldValue(), ageMs: age };
    }

    if (hold?.hard) throw new Error(hold.reason);

    try {
      const got = await load();
      this.lists.set(key, { at: this.now(), value: got.value });

      // what a list returns is a full item: later single reads of them are hits
      for (const i of got.items) this.put(i.repo, i.number, i);

      this.trimLists();

      return { value: got.value, ageMs: 0 };
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);

      if (held) return { value: heldValue(), ageMs: age, error };

      throw e;
    }
  }

  private trimLists(): void {
    for (const k of this.lists.keys()) {
      if (this.lists.size <= 200) break;
      this.lists.delete(k);
    }
  }

  /** One GraphQL call for `numbers`, joined with every other miss of the repo that starts within the window. */
  private fetchItems(repo: string, numbers: readonly number[]): Promise<void> {
    const cur = this.pending.get(repo);

    if (cur) {
      for (const n of numbers) cur.numbers.add(n);

      return cur.flight;
    }

    const entry = { numbers: new Set(numbers), flight: Promise.resolve() };
    this.pending.set(repo, entry);

    entry.flight = (async () => {
      await this.sleep(this.windowMs);
      this.pending.delete(repo);
      await this.runItems(repo, [...entry.numbers].sort((a, b) => a - b));
    })();

    return entry.flight;
  }

  private async runItems(repo: string, all: number[]): Promise<void> {
    const [owner, name] = repo.split("/");

    for (let i = 0; i < all.length; i += ITEMS_PER_QUERY) {
      const page = all.slice(i, i + ITEMS_PER_QUERY);
      const parsed = await this.graphql(["-f", "query=" + buildItemsQuery(page), "-f", "owner=" + owner, "-f", "name=" + name], (out) => parseItems(out, repo, page));
      this.counters.items += page.length;

      for (const n of page) this.put(repo, n, parsed.value[n] ?? null);
    }
  }

  /** Run one query, note its cost and the points left, and feed a failure to the rate gate. */
  async graphql<T>(args: string[], parse: (out: string) => Parsed<T>): Promise<Parsed<T>> {
    const r = await this.o.run(["api", "graphql", ...args]);
    this.counters.calls++;

    try {
      const parsed = parse(r.stdout);
      this.counters.points += parsed.cost ?? 0;

      if (parsed.remaining !== undefined) this.remaining = parsed.remaining;

      if (parsed.resetAt !== undefined) this.resetAt = parsed.resetAt;

      return parsed;
    } catch (e) {
      const text = (e instanceof Error ? e.message : String(e)) + (r.stderr ? ": " + r.stderr.trim().split("\n")[0] : "");
      this.o.onLimited?.(text + " " + r.stderr);

      throw new Error(text);
    }
  }
}

const headMoved = (h: Held, want: string | undefined): boolean => want !== undefined && h.item?.headSha !== undefined && h.item.headSha !== want;

const staleLive = (h: Held, r: ReadOptions): boolean => h.dirty === true && r.need === Need.State && !!h.item && !isImmutable(h.item);

/** What a PR view does not carry stays from the full read of the same commit. */
function keepFromFull(item: GhItem, was: GhItem | null | undefined): void {
  if (!was || was.kind !== ItemKind.Pr || !was.complete || was.headSha !== item.headSha) return;
  setField(item, "head", was.head);
  setField(item, "base", was.base);
  setField(item, "body", was.body);
  setField(item, "closes", was.closes);
  setField(item, "closedAt", was.closedAt);
  setField(item, "mergedAt", was.mergedAt);
  item.complete = true;
}

function seedItem(repo: string, n: number, v: PrView, was: GhItem | null | undefined): GhItem {
  const item: GhItem = {
    number: n,
    kind: ItemKind.Pr,
    repo,
    title: v.title ?? was?.title ?? "",
    state: v.state ?? "OPEN",
    url: v.url ?? "",
    labels: (v.labels ?? []).map((l) => l.name),
    complete: false,
    checks: (v.statusCheckRollup ?? []).length === 0 ? "NONE" : rollupState(v),
  };

  setField(item, "isDraft", v.isDraft);
  setField(item, "updatedAt", v.updatedAt);
  setField(item, "headSha", v.headRefOid);
  setField(item, "mergeable", v.mergeable);
  setField(item, "mergeStateStatus", v.mergeStateStatus);
  setField(item, "reviewDecision", v.reviewDecision);
  setField(item, "unresolved", v.humanUnresolved === undefined && v.botUnresolved === undefined ? undefined : (v.humanUnresolved ?? 0) + (v.botUnresolved ?? 0));
  setField(item, "author", v.author?.login);

  keepFromFull(item, was);

  return item;
}

/** A PR view's check rollup as one state: any failure fails, else any pending is pending, else success. */
function rollupState(v: PrView): string {
  const cs = v.statusCheckRollup ?? [];
  const failed = cs.some((c) => ["FAILURE", "ERROR", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"].includes(c.conclusion ?? c.state ?? ""));

  if (failed) return "FAILURE";
  const pending = cs.some(isRunning);

  return pending ? "PENDING" : "SUCCESS";
}
