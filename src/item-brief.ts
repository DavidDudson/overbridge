import type { GhReply, GhRequest } from "./gh-bulk-api";
import { type GhItem, ItemKind, type ItemComment, Need, searchText } from "./gh-bulk";
import { type BranchFacts, branchStamp, needsStamp, type UniqueMode } from "./branch-unique";
import type { ItemNode, Provider } from "./pm/provider";

/** `overbridge item brief <id>`: one read of an item, its PRs, claim and branch; a failed step ends with `{ok:false, step, done, next}`. Pure over injected readers. */

export const BODY_MAX_CHARS = 4000;

const PRS_PER_HEAD = 5;
const PRS_PER_SEARCH = 10;

/** Single-quote `text` for a shell, so an untrusted title in a `next` command is never expanded. */
const shellQuote = (text: string): string => "'" + text.replace(/'/g, "'\\''") + "'";

const Step = { Item: "item", Branch: "branch", Prs: "prs", Claim: "claim", Lineage: "lineage" } as const;

type Step = (typeof Step)[keyof typeof Step];

export interface BriefClaim {
  ws: string;
  repo: string;
  branch: string;
}

export interface BriefDeps {
  provider: Pick<Provider, "name" | "title" | "link" | "lineage" | "branchName" | "idFromBranch">;
  /** `owner/name` of the directory's repo; GitHub reads (body, comments, PRs) need it. */
  slug: string | undefined;
  ask: (req: GhRequest) => Promise<GhReply>;
  /** Local and origin branch names. */
  branches: () => string[];
  /** Every claim in this overbridge root. */
  claims: () => BriefClaim[];
  /** This workspace, when there is one. */
  self: string | undefined;
  fresh: boolean;
  /** `branch.unique`; default `collision`. */
  unique?: UniqueMode;
  /** Epoch milliseconds for the branch stamp. */
  now?: () => number;
  /** Commits a branch holds that the default branch lacks, undefined when git cannot tell. Without it a stale branch counts as live. */
  ahead?: (branch: string) => number | undefined;
}

interface BriefPr {
  number: number;
  state: string;
  draft?: boolean;
  head?: string;
  title: string;
  url: string;
  checks?: string;
}

interface Brief {
  ok: true;
  id: string;
  title: string;
  url: string;
  state?: string;
  labels: string[];
  body?: string;
  bodyTruncated?: boolean;
  comments: { total: number; shown: ItemComment[] };
  lineage: ItemNode[];
  prs: BriefPr[];
  /** Branches (local or on origin) whose name carries the item id, other than those of a listed PR. */
  branches: string[];
  proposedBranch: string;
  /** Workspaces claiming the proposed branch, a branch naming the item or a listed PR's head. */
  claimedBy: BriefClaim[];
  /** This workspace is one of them. */
  mine: boolean;
}

interface BriefFailure {
  ok: false;
  step: Step;
  error: string;
  /** Steps that finished before it. */
  done: Step[];
  /** The command that finishes the failed step by hand. */
  next: string;
}

export type BriefResult = Brief | BriefFailure;

const prOf = (i: GhItem): BriefPr => {
  const pr: BriefPr = { number: i.number, state: i.state, title: i.title, url: i.url };

  if (i.isDraft !== undefined) pr.draft = i.isDraft;

  if (i.head !== undefined) pr.head = i.head;

  if (i.checks !== undefined) pr.checks = i.checks;

  return pr;
};

class StepError extends Error {
  constructor(
    readonly step: Step,
    message: string,
    readonly next: string,
  ) {
    super(message);
  }
}

/** Run one step; any throw becomes a StepError naming the step and the command that finishes it by hand. */
async function guarded<T>(step: Step, next: string, run: () => T | Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (e) {
    throw new StepError(step, e instanceof Error ? e.message : String(e), next);
  }
}

interface ItemRead {
  title: string;
  issue: GhItem | undefined;
}

async function readItem(id: string, number: number | undefined, deps: BriefDeps): Promise<ItemRead> {
  let title: string | undefined;
  let issue: GhItem | undefined;

  if (number !== undefined && deps.slug !== undefined) {
    const reply = await deps.ask({ op: "items", repo: deps.slug, numbers: [number], need: Need.Meta, body: true, links: true, fresh: deps.fresh });
    issue = reply.items?.[number]?.item ?? undefined;

    if (!issue && reply.error) throw new Error(reply.error);
    title = issue?.title;
  } else {
    title = deps.provider.title(id);
  }

  if (title === undefined) throw new Error(id + ": not found");

  return { title, issue };
}

interface PrRead {
  found: Map<number, GhItem>;
  mergedPr: boolean;
  openOnBase: boolean;
}

/** Open PRs that close the issue; a full read, so each entry carries its head branch. */
async function readClosing(slug: string, numbers: number[], deps: BriefDeps): Promise<GhItem[]> {
  if (numbers.length === 0) return [];

  const reply = await deps.ask({ op: "items", repo: slug, numbers, need: Need.State, links: true, fresh: deps.fresh });
  const reads = Object.values(reply.items ?? {});

  if (reply.error && reads.length === 0) throw new Error(reply.error);

  return reads.flatMap((read) => (read.item && read.item.kind === ItemKind.Pr && read.item.state === "OPEN" ? [read.item] : []));
}

/** Open PRs whose head is the plain branch name, that close the issue, or that name the id. */
async function readPrs(slug: string, base: string, id: string, issue: GhItem | undefined, deps: BriefDeps): Promise<PrRead> {
  const found = new Map<number, GhItem>();
  const onBranch = await deps.ask({ op: "heads", repo: slug, heads: [base], state: "all", limit: PRS_PER_HEAD, fresh: deps.fresh });

  if (onBranch.error && !onBranch.list) throw new Error(onBranch.error);

  const onBase = onBranch.list ?? [];

  for (const p of onBase) if (p.state === "OPEN") found.set(p.number, p);
  const closing = (issue?.closedBy ?? []).filter((p) => p.state === "OPEN" && !found.has(p.number)).map((p) => p.number);

  for (const pr of await readClosing(slug, closing, deps)) found.set(pr.number, pr);

  const mentions = await deps.ask({ op: "search", query: searchText({ repo: slug, kind: ItemKind.Pr, state: "open", text: id }), limit: PRS_PER_SEARCH, fresh: deps.fresh });

  if (mentions.error && !mentions.list) throw new Error(mentions.error);

  for (const p of mentions.list ?? []) found.set(p.number, p);

  return { found, mergedPr: onBase.some((p) => p.state === "MERGED"), openOnBase: onBase.some((p) => p.state === "OPEN") };
}

interface ProposeInput {
  id: string;
  title: string;
  base: string;
  prRead: PrRead;
  claimedBase: boolean;
}

function proposeBranch(input: ProposeInput, deps: BriefDeps): string {
  const { id, title, base } = input;
  const mode = deps.unique ?? "collision";
  const exists = deps.branches().some((b) => b.replace(/^origin\//, "") === base);

  const facts: BranchFacts = {
    exists,
    openPr: input.prRead.openOnBase,
    mergedPr: input.prRead.mergedPr,
    claimed: input.claimedBase,
    ahead: exists ? deps.ahead?.(base) : undefined,
  };

  const claimedForItem = deps.claims().find((c) => deps.provider.idFromBranch(c.branch) === id);

  if (claimedForItem && !facts.claimed) return claimedForItem.branch;

  if (needsStamp(mode, facts)) return deps.provider.branchName({ id, title, stamp: branchStamp((deps.now ?? Date.now)()) });

  return base;
}

interface ClaimsAround {
  branches: string[];
  claimedBy: BriefClaim[];
}

function claimsAround(id: string, proposed: string, prHeads: Set<string>, deps: BriefDeps): ClaimsAround {
  const named = [...new Set(deps.branches().map((b) => b.replace(/^origin\//, "")))].filter((b) => b !== "HEAD" && deps.provider.idFromBranch(b) === id);
  const wanted = new Set([proposed, ...named, ...prHeads]);

  return { branches: named.filter((b) => !prHeads.has(b)), claimedBy: deps.claims().filter((c) => wanted.has(c.branch)) };
}

/** Read the brief for `id`. */
export async function buildBrief(rawId: string, deps: BriefDeps): Promise<BriefResult> {
  const done: Step[] = [];

  try {
    return await runBrief(rawId.replace(/^#/, ""), deps, done);
  } catch (e) {
    if (e instanceof StepError) return { ok: false, step: e.step, error: e.message, done, next: e.next };

    throw e;
  }
}

async function runBrief(id: string, deps: BriefDeps, done: Step[]): Promise<Brief> {
  const number = deps.provider.name === "github" && /^\d+$/.test(id) ? Number(id) : undefined;
  const { title, issue } = await guarded(Step.Item, "overbridge item view " + id, () => readItem(id, number, deps));
  done.push(Step.Item);

  const branchNext = "overbridge item branch " + id + " --title " + shellQuote(title);
  const base = await guarded(Step.Branch, branchNext, () => deps.provider.branchName({ id, title }));
  done.push(Step.Branch);

  const emptyPrs: PrRead = { found: new Map(), mergedPr: false, openOnBase: false };
  const slug = deps.slug;
  const prRead = slug ? await guarded(Step.Prs, "overbridge gh prs --head " + base + " --json", () => readPrs(slug, base, id, issue, deps)) : emptyPrs;
  done.push(Step.Prs);

  const statusNext = "overbridge status --all";
  const claimedBase = await guarded(Step.Claim, statusNext, () => deps.claims().some((c) => c.branch === base));
  const proposed = await guarded(Step.Branch, branchNext, () => proposeBranch({ id, title, base, prRead, claimedBase }, deps));

  const prs = [...prRead.found.values()].map(prOf);
  const prHeads = new Set(prs.flatMap((p) => p.head ?? []));
  const { branches, claimedBy } = await guarded(Step.Claim, statusNext, () => claimsAround(id, proposed, prHeads, deps));
  done.push(Step.Claim);

  const lineage = await guarded(Step.Lineage, "overbridge item brief " + id + " --fresh", () => deps.provider.lineage(id));

  const brief: Brief = {
    ok: true,
    id,
    title,
    url: issue?.url || deps.provider.link(id),
    labels: issue?.labels ?? [],
    comments: { total: issue?.commentCount ?? 0, shown: issue?.comments ?? [] },
    lineage,
    prs,
    branches,
    proposedBranch: proposed,
    claimedBy,
    mine: deps.self !== undefined && claimedBy.some((c) => c.ws === deps.self),
  };

  return withIssueText(brief, issue);
}

function withIssueText(brief: Brief, issue: GhItem | undefined): Brief {
  if (issue?.state) brief.state = issue.state;

  if (issue?.body !== undefined) {
    brief.body = issue.body.slice(0, BODY_MAX_CHARS);

    if (issue.body.length > BODY_MAX_CHARS) brief.bodyTruncated = true;
  }

  return brief;
}
