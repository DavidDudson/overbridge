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

export const Step = { Item: "item", Branch: "branch", Prs: "prs", Claim: "claim", Lineage: "lineage" } as const;

export type Step = (typeof Step)[keyof typeof Step];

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

export interface BriefPr {
  number: number;
  state: string;
  draft?: boolean;
  head?: string;
  title: string;
  url: string;
  checks?: string;
}

export interface Brief {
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

export interface BriefFailure {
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

/** Read the brief for `id`. */
export async function buildBrief(rawId: string, deps: BriefDeps): Promise<BriefResult> {
  const id = rawId.replace(/^#/, "");
  const done: Step[] = [];
  const number = deps.provider.name === "github" && /^\d+$/.test(id) ? Number(id) : undefined;
  const fail = (step: Step, error: string, next: string): BriefFailure => ({ ok: false, step, error, done, next });
  const github = number !== undefined && deps.slug !== undefined;

  let title: string | undefined;
  let issue: GhItem | undefined;

  try {
    if (github) {
      const reply = await deps.ask({ op: "items", repo: deps.slug!, numbers: [number], need: Need.Meta, body: true, links: true, fresh: deps.fresh });
      issue = reply.items?.[number]?.item ?? undefined;

      if (!issue && reply.error) throw new Error(reply.error);
      title = issue?.title;
    } else {
      title = deps.provider.title(id);
    }

    if (title === undefined) throw new Error(id + ": not found");
  } catch (e) {
    return fail(Step.Item, e instanceof Error ? e.message : String(e), "overbridge item view " + id);
  }

  done.push(Step.Item);

  let base: string;

  try {
    base = deps.provider.branchName({ id, title });
  } catch (e) {
    return fail(Step.Branch, e instanceof Error ? e.message : String(e), "overbridge item branch " + id + " --title " + shellQuote(title));
  }

  done.push(Step.Branch);

  // prs: open PRs whose head is the plain branch name, that close the issue, or that name the id
  const found = new Map<number, GhItem>();
  let mergedPr = false;
  let openOnBase = false;

  try {
    if (deps.slug) {
      const onBranch = await deps.ask({ op: "heads", repo: deps.slug, heads: [base], state: "all", limit: PRS_PER_HEAD, fresh: deps.fresh });

      if (onBranch.error && !onBranch.list) throw new Error(onBranch.error);

      const onBase = onBranch.list ?? [];
      mergedPr = onBase.some((p) => p.state === "MERGED");
      openOnBase = onBase.some((p) => p.state === "OPEN");

      for (const p of onBase) if (p.state === "OPEN") found.set(p.number, p);
      const closing = (issue?.closedBy ?? []).filter((p) => p.state === "OPEN" && !found.has(p.number)).map((p) => p.number);

      if (closing.length > 0) {
        // links: a full read, so the entry always carries its head branch
        const reply = await deps.ask({ op: "items", repo: deps.slug, numbers: closing, need: Need.State, links: true, fresh: deps.fresh });
        const reads = Object.values(reply.items ?? {});

        if (reply.error && reads.length === 0) throw new Error(reply.error);

        for (const read of reads) if (read.item && read.item.kind === ItemKind.Pr && read.item.state === "OPEN") found.set(read.item.number, read.item);
      }

      const mentions = await deps.ask({ op: "search", query: searchText({ repo: deps.slug, kind: ItemKind.Pr, state: "open", text: id }), limit: PRS_PER_SEARCH, fresh: deps.fresh });

      if (mentions.error && !mentions.list) throw new Error(mentions.error);

      for (const p of mentions.list ?? []) found.set(p.number, p);
    }
  } catch (e) {
    return fail(Step.Prs, e instanceof Error ? e.message : String(e), "overbridge gh prs --head " + base + " --json");
  }

  done.push(Step.Prs);
  let proposed = base;
  let claimedBase: boolean;

  try {
    claimedBase = deps.claims().some((c) => c.branch === base);
  } catch (e) {
    return fail(Step.Claim, e instanceof Error ? e.message : String(e), "overbridge status --all");
  }

  try {
    const mode = deps.unique ?? "collision";
    const exists = deps.branches().some((b) => b.replace(/^origin\//, "") === base);

    const facts: BranchFacts = {
      exists,
      openPr: openOnBase,
      mergedPr,
      claimed: claimedBase,
      ahead: exists ? deps.ahead?.(base) : undefined,
    };

    const claimedForItem = deps.claims().find((c) => deps.provider.idFromBranch(c.branch) === id);

    if (claimedForItem && !facts.claimed) proposed = claimedForItem.branch;
    else if (needsStamp(mode, facts)) proposed = deps.provider.branchName({ id, title, stamp: branchStamp((deps.now ?? Date.now)()) });
  } catch (e) {
    return fail(Step.Branch, e instanceof Error ? e.message : String(e), "overbridge item branch " + id + " --title " + shellQuote(title));
  }

  const prs = [...found.values()].map(prOf);
  const prHeads = new Set(prs.flatMap((p) => p.head ?? []));
  let branches: string[];
  let claimedBy: BriefClaim[];

  try {
    const named = [...new Set(deps.branches().map((b) => b.replace(/^origin\//, "")))].filter((b) => b !== "HEAD" && deps.provider.idFromBranch(b) === id);
    branches = named.filter((b) => !prHeads.has(b));
    const wanted = new Set([proposed, ...named, ...prHeads]);
    claimedBy = deps.claims().filter((c) => wanted.has(c.branch));
  } catch (e) {
    return fail(Step.Claim, e instanceof Error ? e.message : String(e), "overbridge status --all");
  }

  done.push(Step.Claim);
  let lineage: ItemNode[];

  try {
    lineage = deps.provider.lineage(id);
  } catch (e) {
    return fail(Step.Lineage, e instanceof Error ? e.message : String(e), "overbridge item brief " + id + " --fresh");
  }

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

  if (issue?.state) brief.state = issue.state;

  if (issue?.body !== undefined) {
    brief.body = issue.body.slice(0, BODY_MAX_CHARS);

    if (issue.body.length > BODY_MAX_CHARS) brief.bodyTruncated = true;
  }

  return brief;
}
