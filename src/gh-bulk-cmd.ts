import { parseArgs } from "node:util";
import { DEFAULT_FIELDS, ageText, type GhItem, GhBulk, ITEM_FIELDS, type ItemRead, itemLine, linkedLines, Need, pick, PR_ONLY_FIELDS, searchText, STATE_FIELDS, ItemKind } from "./gh-bulk";
import { type GhReply, type GhRequest, runGhRequest } from "./gh-bulk-api";
import { OverbridgeError } from "./util";

/** `overbridge gh`: bulk, cached GitHub reads. Each subcommand is one request to the server, which answers from its shared cache or one GraphQL call. */

export const GH_USAGE = `usage: overbridge gh issues <n|owner/repo#n>... [--repo r] [--fields a,b] [--body] [--json] [--fresh]   issues and PRs together, one query
       overbridge gh pr-state [<n>...] [--repo r] [--json] [--fresh]                 checks, mergeability, review decision, unresolved threads (no number: this workspace's PR)
       overbridge gh linked <n>... [--repo r] [--json]                               PRs that close an issue / issues a PR closes
       overbridge gh prs [--head <branch>... | --search <text>] [--state open|closed|merged|all] [--repo r] [--limit n] [--json] [--fresh]
       overbridge gh search <query> [--repo r] [--type issues|prs] [--limit n] [--json] [--fresh]
Reads come from the server's shared cache and say how old they are; --fresh reads live. Writes and bodies of comments are not here: use gh.`;

export const ALL_FIELDS: readonly string[] = [...ITEM_FIELDS, ...PR_ONLY_FIELDS, "closedBy"];

/** A number as typed: `12`, `#12`, or `owner/name#12`. */
export function parseRef(token: string, repo: string | undefined) {
  const m = /^(?:([\w.-]+\/[\w.-]+))?#?(\d+)$/.exec(token.replace(/^#/, "#"));
  const slug = m?.[1] ?? repo;

  if (!m || !slug) throw new OverbridgeError(m ? "no repo for '" + token + "': pass --repo owner/name, or run inside a repo" : "'" + token + "' is not an issue or PR number");
  const number = Number(m[2]);

  if (!Number.isInteger(number) || number <= 0) throw new OverbridgeError("'" + token + "' is not an issue or PR number");

  return { repo: slug, number };
}

/** The numbers grouped by repo, in the order first seen. */
export function groupRefs(tokens: readonly string[], repo: string | undefined): Map<string, number[]> {
  const out = new Map<string, number[]>();

  for (const t of tokens) {
    const r = parseRef(t, repo);
    const list = out.get(r.repo) ?? out.set(r.repo, []).get(r.repo)!;

    if (!list.includes(r.number)) list.push(r.number);
  }

  return out;
}

export interface ClaimedPr {
  repo: string;
  pr: number;
  head?: string;
}

export interface GhDeps {
  /** The server's answer, or undefined when none could answer. */
  send: (req: GhRequest) => Promise<GhReply | undefined>;
  /** The default repo: this directory's, else the workspace's only one. */
  repo: () => string | undefined;
  /** This workspace's claimed PR and the local head, for `pr-state` with no number. */
  claimed: () => ClaimedPr | undefined;
  out: (text: string) => void;
  err: (text: string) => void;
  /** A one-shot store for a run with no server. */
  local?: GhBulk;
}

const fieldsOf = (raw: string | undefined, fallback: readonly string[], body: boolean): string[] => {
  const list = raw === undefined ? [...fallback] : raw.split(",").map((f) => f.trim()).filter(Boolean);
  const bad = list.find((f) => !ALL_FIELDS.includes(f));

  if (bad) throw new OverbridgeError("unknown field '" + bad + "'; fields: " + ALL_FIELDS.join(", "));

  if (body && !list.includes("body")) list.push("body");

  return list;
};

const seen = (r: ItemRead): string => (r.source === "live" ? "live" : "cached " + ageText(r.ageMs) + (r.source === "stale" ? ", refreshing" : ""));

/** Render `asked` numbers' reads: a line per item (or JSON) with its age. */
export function renderItems(asked: readonly number[], items: Record<number, ItemRead>, o: { json: boolean; fields: readonly string[]; state: boolean }): string[] {
  if (o.json) {
    return [
      JSON.stringify(
        asked.map((n) => {
          const r = items[n];

          if (!r) return { number: n, error: "not read" };

          if (!r.item) return { number: n, error: "not found" };

          return { ...pick(r.item, o.fields), source: r.source, ageSec: Math.round(r.ageMs / 1000) };
        }),
      ),
    ];
  }

  return asked.map((n) => {
    const r = items[n];

    if (!r) return "#" + n + " not read";

    return r.item ? itemLine(r.item, { state: o.state }) + "  (" + seen(r) + ")" : "#" + n + " not found  (" + seen(r) + ")";
  });
}

function listLines(items: readonly GhItem[], json: boolean, fields: readonly string[], age: string, total?: number): string[] {
  if (json) return [JSON.stringify(items.map((i) => ({ ...pick(i, fields), repo: i.repo })))];
  const lines = items.map((i) => (i.repo ? i.repo + " " : "") + itemLine(i));
  lines.push(items.length === 0 ? "no matches  (" + age + ")" : "(" + age + (total !== undefined && total > items.length ? "; " + total + " match, showing " + items.length : "") + ")");

  return lines;
}

const OPTIONS = {
  repo: { type: "string" as const },
  fields: { type: "string" as const },
  body: { type: "boolean" as const },
  json: { type: "boolean" as const },
  fresh: { type: "boolean" as const },
  head: { type: "string" as const, multiple: true as const },
  search: { type: "string" as const },
  state: { type: "string" as const },
  type: { type: "string" as const },
  limit: { type: "string" as const },
};

interface CliValues {
  repo?: string;
  fields?: string;
  body?: boolean;
  json?: boolean;
  fresh?: boolean;
  head?: string[];
  search?: string;
  state?: string;
  type?: string;
  limit?: string;
}

interface GhCtx {
  deps: GhDeps;
  values: CliValues;
  positionals: string[];
  repo: string | undefined;
  json: boolean;
  fresh: boolean;
  limit: number;
  ask: (req: GhRequest) => Promise<GhReply>;
}

const ageOf = (reply: GhReply): string => (reply.ageMs ? "cached " + ageText(reply.ageMs) : "live");

async function itemsCmd(c: GhCtx, tokens: string[], need: Need, fields: string[], state: boolean): Promise<number> {
  const { deps, json, fresh } = c;
  const groups = groupRefs(tokens, c.repo);
  const replies = await Promise.all([...groups].map(([r, numbers]) => c.ask({ op: "items", repo: r, numbers, need, fresh, body: c.values.body === true, links: false }).then((reply) => ({ numbers, reply }))));
  const lines: string[] = [];
  let failed = 0;

  for (const { numbers, reply } of replies) {
    lines.push(...renderItems(numbers, reply.items ?? {}, { json, fields, state }));

    if (reply.error) deps.err("overbridge gh: " + reply.error);

    if (numbers.some((n) => !reply.items?.[n])) failed = 1;
  }

  // one JSON document, not one per repo
  deps.out((json && replies.length > 1 ? "[" + lines.flatMap((l) => l.slice(1, -1) || []).join(",") + "]" : lines.join("\n")) + "\n");

  return failed;
}

async function prStateCmd(c: GhCtx): Promise<number> {
  const { deps, values, positionals } = c;
  const claim = positionals.length === 0 ? deps.claimed() : undefined;

  if (positionals.length === 0 && !claim) throw new OverbridgeError("no PR number given and this workspace has no single claimed PR: overbridge gh pr-state <n>...");
  const tokens = positionals.length > 0 ? positionals : [claim!.repo + "#" + claim!.pr];
  const fields = fieldsOf(values.fields, STATE_FIELDS, false);

  if (!claim?.head) return itemsCmd(c, tokens, Need.State, fields, true);
  const reply = await c.ask({ op: "items", repo: claim.repo, numbers: [claim.pr], need: Need.State, heads: { [claim.pr]: claim.head }, fresh: c.fresh });
  deps.out(renderItems([claim.pr], reply.items ?? {}, { json: c.json, fields, state: true }).join("\n") + "\n");

  if (reply.error) deps.err("overbridge gh: " + reply.error);

  return reply.items?.[claim.pr] ? 0 : 1;
}

async function linkedCmd(c: GhCtx): Promise<number> {
  if (c.positionals.length === 0) throw new OverbridgeError(GH_USAGE);
  const lines: string[] = [];

  for (const [r, numbers] of groupRefs(c.positionals, c.repo)) {
    const reply = await c.ask({ op: "items", repo: r, numbers, need: Need.Meta, links: true, fresh: c.fresh });
    const reads = numbers.map((n) => reply.items?.[n]);

    if (c.json) lines.push(JSON.stringify(numbers.map((n, i) => ({ number: n, kind: reads[i]?.item?.kind, closes: reads[i]?.item?.closes, closedBy: reads[i]?.item?.closedBy }))));
    else lines.push(...linkedLines(reads.map((x) => x?.item ?? null), numbers));

    if (reply.error) c.deps.err("overbridge gh: " + reply.error);
  }

  c.deps.out(lines.join("\n") + "\n");

  return 0;
}

function printList(c: GhCtx, reply: GhReply, fields: string[], withTotal: boolean): void {
  c.deps.out(listLines(reply.list ?? [], c.json, fields, ageOf(reply), withTotal ? reply.total : undefined).join("\n") + "\n");

  if (reply.error) c.deps.err("overbridge gh: " + reply.error);
}

async function prsCmd(c: GhCtx): Promise<number> {
  const { values, repo } = c;
  const state = values.state ?? "open";
  const fields = fieldsOf(values.fields, [...DEFAULT_FIELDS, "head", "checks", "mergeable"], false);
  const heads = values.head ?? [];

  if (heads.length > 0) {
    if (!repo) throw new OverbridgeError("no repo: pass --repo owner/name, or run inside a repo");
    printList(c, await c.ask({ op: "heads", repo, heads, state, limit: c.limit, fresh: c.fresh }), fields, false);

    return 0;
  }

  if (values.search === undefined) throw new OverbridgeError(GH_USAGE);
  printList(c, await c.ask({ op: "search", query: searchText({ repo, kind: ItemKind.Pr, state, text: values.search }), limit: c.limit, fresh: c.fresh }), fields, true);

  return 0;
}

async function searchCmd(c: GhCtx): Promise<number> {
  const { values, positionals } = c;

  if (positionals.length === 0) throw new OverbridgeError(GH_USAGE);
  const kind = values.type === "prs" ? ItemKind.Pr : values.type === "issues" ? ItemKind.Issue : undefined;

  if (values.type !== undefined && !kind) throw new OverbridgeError("--type takes issues or prs");
  // an explicit --repo only: a search is the one read that may span repos
  const reply = await c.ask({ op: "search", query: searchText({ repo: values.repo, kind, state: values.state, text: positionals.join(" ") }), limit: c.limit, fresh: c.fresh });
  printList(c, reply, fieldsOf(values.fields, DEFAULT_FIELDS, false), true);

  return 0;
}

function parseCli(rest: string[]): { values: CliValues; positionals: string[] } {
  try {
    return parseArgs({ args: rest, options: OPTIONS, allowPositionals: true, strict: true });
  } catch (e) {
    throw new OverbridgeError((e instanceof Error ? e.message : String(e)) + "\n" + GH_USAGE);
  }
}

function makeCtx(rest: string[], deps: GhDeps): GhCtx {
  const { values, positionals } = parseCli(rest);
  const limit = values.limit === undefined ? 30 : Number(values.limit);

  if (!Number.isInteger(limit) || limit <= 0) throw new OverbridgeError("--limit takes a positive number");

  const ask = async (req: GhRequest): Promise<GhReply> => {
    const served = await deps.send(req);

    if (served) return served;
    const local = deps.local ?? new GhBulk({ run: (await import("./pr-batch")).ghRun });

    return runGhRequest(local, req);
  };

  if (values.repo !== undefined && !/^[\w.-]+\/[\w.-]+$/.test(values.repo)) throw new OverbridgeError("--repo must be owner/name, got '" + values.repo + "'; for example: overbridge gh issues 12 --repo acme/app");

  return { deps, values, positionals, repo: values.repo === undefined ? deps.repo() : values.repo, json: values.json === true, fresh: values.fresh === true, limit, ask };
}

export async function ghCommand(args: string[], deps: GhDeps): Promise<number> {
  const [sub, ...rest] = args;
  const c = makeCtx(rest, deps);

  switch (sub) {
    case "issues":
    case "items":
    case "view": {
      if (c.positionals.length === 0) throw new OverbridgeError(GH_USAGE);

      return itemsCmd(c, c.positionals, Need.Meta, fieldsOf(c.values.fields, DEFAULT_FIELDS, c.values.body === true), false);
    }

    case "pr-state":
      return prStateCmd(c);

    case "linked":
      return linkedCmd(c);

    case "prs":
      return prsCmd(c);

    case "search":
      return searchCmd(c);

    default:
      throw new OverbridgeError(GH_USAGE);
  }
}
