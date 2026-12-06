import type { GhReply, GhRequest } from "./gh-bulk-api";
import { type GhItem, ItemKind, Need, searchText } from "./gh-bulk";
import type { ItemNode, Provider } from "./pm/provider";

/**
 * `overbridge item brief <id>`: what start-item, scope-item and loop-item read about an item in one call: the item, its
 * newest comments, its lineage, the open PRs and branches that name it, the workspaces that claim it and the branch it
 * would get. Pure over injected readers. Every step is a read, so a run can be repeated; the first step to fail ends the
 * run with `{ok:false, step, done, next}`, where `next` is the exact command that finishes it by hand.
 */

export const BODY_MAX = 4000;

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
  comments: { total: number; shown: { author?: string; at?: string; body: string }[] };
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
export async function buildBrief(id: string, deps: BriefDeps): Promise<BriefResult> {
  const done: Step[] = [];
  const number = deps.provider.name === "github" && /^#?\d+$/.test(id) ? Number(id.replace("#", "")) : undefined;
  const fail = (step: Step, error: string, next: string): BriefFailure => ({ ok: false, step, error, done, next });
  const github = number !== undefined && deps.slug !== undefined;

  // item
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

  // branch
  let proposed: string;

  try {
    proposed = deps.provider.branchName({ id, title });
  } catch (e) {
    return fail(Step.Branch, e instanceof Error ? e.message : String(e), "overbridge item branch " + id + " --title " + JSON.stringify(title));
  }

  done.push(Step.Branch);

  // prs: the open PRs that close the issue, whose head is the proposed branch, or (not GitHub issues) that name the id
  const found = new Map<number, GhItem>();

  try {
    if (deps.slug) {
      const heads = await deps.ask({ op: "heads", repo: deps.slug, heads: [proposed], state: "open", limit: 5, fresh: deps.fresh });

      for (const p of heads.list ?? []) found.set(p.number, p);

      if (heads.error && !heads.list) throw new Error(heads.error);
      const closing = (issue?.closedBy ?? []).filter((p) => p.state === "OPEN" && !found.has(p.number)).map((p) => p.number);

      if (closing.length > 0) {
        const reply = await deps.ask({ op: "items", repo: deps.slug, numbers: closing, need: Need.State, fresh: deps.fresh });

        for (const read of Object.values(reply.items ?? {})) if (read.item && read.item.kind === ItemKind.Pr && read.item.state === "OPEN") found.set(read.item.number, read.item);
      }

      if (!github) {
        const reply = await deps.ask({ op: "search", query: searchText({ repo: deps.slug, kind: ItemKind.Pr, state: "open", text: id }), limit: 10, fresh: deps.fresh });

        for (const p of reply.list ?? []) found.set(p.number, p);
      }
    }
  } catch (e) {
    return fail(Step.Prs, e instanceof Error ? e.message : String(e), "overbridge gh prs --head " + proposed + " --json");
  }

  done.push(Step.Prs);
  const prs = [...found.values()].map(prOf);
  const heads = new Set(prs.flatMap((p) => p.head ?? []));
  let branches: string[];
  let claimedBy: BriefClaim[];

  try {
    const named = [...new Set(deps.branches().map((b) => b.replace(/^origin\//, "")))].filter((b) => b !== "HEAD" && deps.provider.idFromBranch(b) === id);
    branches = named.filter((b) => !heads.has(b));
    const wanted = new Set([proposed, ...named, ...heads]);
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
    brief.body = issue.body.slice(0, BODY_MAX);

    if (issue.body.length > BODY_MAX) brief.bodyTruncated = true;
  }

  return brief;
}
