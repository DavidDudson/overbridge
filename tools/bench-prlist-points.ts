/**
 * GraphQL points per hour of the PR list refresh over one simulated day, TypeScript path: the twin of
 * `crates/obd/examples/prlist_points.rs` (the Rust path). Both replay `crates/ob-gh/tests/fixtures/prlist-day.json` against a scripted GitHub:
 * the same PRs (the four recorded in `prlist-read.json`), the same timeline, the same query cost model, so a difference is the refresh code.
 * The pane's refresh (every `tickMs`) goes through the server's 30 s TTL, then `refreshPrList` with the runner replaced by the script.
 * Run: `bun tools/bench-prlist-points.ts`. Not a live day: see "Points per hour" in docs/architecture.md.
 */
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { RunResult } from "../src/util";

const FIXTURES = join(import.meta.dir, "..", "crates", "ob-gh", "tests", "fixtures");

interface DayEvent {
  at: number;
  pr?: number;
  updatedAt?: string;
  rollup?: string;
  notify?: boolean;
  hint?: boolean;
  burst?: number;
  /** When the burst's notifications were updated. */
  burstAt?: string;
}

export interface DayScript {
  startMs: number;
  durationMs: number;
  tickMs: number;
  pollSeconds: number;
  events: DayEvent[];
}

export interface Outcome {
  points: number;
  perHour: number[];
  calls: Record<string, number>;
  /** Points by call label. */
  cost: Record<string, number>;
}

/** GitHub's documented node limit: a query costs the requests its connections need (each parent node asks one per connection), over 100, at least 1. */
export function queryCost(query: string, ids = 0): number {
  return Math.max(1, Math.round((1 + requestsOf(query, ids)) / 100));
}

/** The requests of `query`'s connections, before GitHub's divide by 100. */
export function requestsOf(query: string, ids = 0): number {
  const fragments = new Map<string, string>();
  let operation = "";
  let last = 0;

  for (const m of query.matchAll(/fragment\s+(\w+)\s+on\s+\w+\s*\{/g)) {
    const bodyStart = (m.index ?? 0) + m[0].length;
    const end = closeOf(query, bodyStart);

    fragments.set(m[1]!, query.slice(bodyStart, end));
    operation += query.slice(last, m.index ?? 0);
    last = end + 1;
  }

  operation += query.slice(last);

  const close = Math.max(0, operation.indexOf(")"));

  return walk(operation.slice(operation.indexOf("{", close)), 1, ids, fragments);
}

/** The index of the brace that closes the one opened just before `from`, or the text's end. */
function closeOf(text: string, from: number): number {
  let depth = 1;

  for (let i = from; i < text.length; i++) {
    depth += text[i] === "{" ? 1 : text[i] === "}" ? -1 : 0;

    if (depth === 0) return i;
  }

  return text.length;
}

/** What `walk` multiplies by and looks fragments up in. */
interface WalkCtx {
  mult: number;
  ids: number;
  fragments: ReadonlyMap<string, string>;
}

/** The cost of one field: a fragment spread costs its fragment, a paged or id-keyed field costs its page and what is inside it. */
function fieldCost(head: string, args: string, inner: string, ctx: WalkCtx): number {
  const { mult, ids, fragments } = ctx;

  if (head.startsWith("...") && !/^\.\.\.\s*on\s/.test(head)) {
    const spread = /^\.\.\.\s*(\w+)$/.exec(head)?.[1];

    return spread && fragments.has(spread) ? walk(fragments.get(spread)!, mult, ids, fragments) : 0;
  }

  const count = /\b(?:first|last):\s*(\d+)/.exec(args)?.[1];
  const byIds = /\bids:\s*\$/.test(args);

  if (count || byIds) return mult + walk(inner, mult * (byIds ? ids : Number(count)), ids, fragments);

  return inner ? walk(inner, mult, ids, fragments) : 0;
}

function walk(text: string, mult: number, ids: number, fragments: ReadonlyMap<string, string>): number {
  const trimmed = text.trim();
  const body = trimmed.startsWith("{") ? trimmed.slice(1, trimmed.endsWith("}") ? -1 : undefined) : trimmed;
  const re = /(\.\.\.\s*on\s+\w+|\.\.\.\s*\w+|(?:\w+\s*:\s*)?\w+)\s*(\([^)]*\))?\s*(\{)?/y;
  let total = 0;
  let i = 0;

  while (i < body.length) {
    re.lastIndex = i;
    const m = /[\s}]/.test(body[i]!) ? null : re.exec(body);

    if (!m) {
      i++;
      continue;
    }

    const [whole, head = "", args = "", open] = m;
    i += whole.length;

    let inner = "";

    if (open) {
      const end = closeOf(body, i);

      inner = body.slice(i, end);
      i = Math.min(end + 1, body.length);
    }

    total += fieldCost(head, args, inner, { mult, ids, fragments });
  }

  return total;
}

/** The parts of a recorded PR node the script moves. */
interface PrNode {
  id: string;
  number: number;
  url: string;
  updatedAt: string;
  commits: { nodes: { commit: { statusCheckRollup?: { state: string } | null } }[] };
}

const hours = (script: DayScript) => Math.ceil(script.durationMs / 3_600_000);

/** The scripted GitHub: PR state moves with the timeline; every call is priced and counted. */
interface GraphqlReply {
  data: object;
}

class World {
  readonly nodes: PrNode[];
  readonly outcome: Outcome;
  private version = 1;
  private feed: { updated_at: string; repo: string; number: number }[] = [];
  private next = 0;
  now = 0;

  constructor(
    private readonly script: DayScript,
    detailQuery: string,
    nodes: PrNode[],
    private readonly probe: string,
  ) {
    this.nodes = structuredClone(nodes);
    this.detail = detailQuery;
    this.outcome = { points: 0, perHour: Array.from({ length: hours(script) }, () => 0), calls: {}, cost: {} };
  }

  readonly detail: string;

  advance(now: number): void {
    this.now = now;

    for (; this.next < this.script.events.length && this.script.startMs + this.script.events[this.next]!.at <= now; this.next++) this.apply(this.script.events[this.next]!);
  }

  private apply(e: DayEvent): void {
    const at = this.script.startMs + e.at;
    const node = e.pr === undefined ? undefined : this.nodes[e.pr];

    if (node) this.applyToNode(node, e, at);

    for (let i = 0; i < (e.burst ?? 0); i++) this.feed.push({ updated_at: e.burstAt ?? "", repo: "x/y", number: 100 + i });

    if (e.notify || e.burst) this.version++;
  }

  private applyToNode(node: PrNode, e: DayEvent, at: number): void {
    if (e.updatedAt) node.updatedAt = e.updatedAt;

    if (e.rollup) {
      const commit = node.commits.nodes[0]!.commit;
      commit.statusCheckRollup = { ...commit.statusCheckRollup, state: e.rollup };
    }

    if (e.notify) this.feed.push({ updated_at: e.updatedAt ?? "", repo: "o/r", number: node.number });

    if (e.hint) {
      mkdirSync(this.hintDir, { recursive: true });
      writeFileSync(join(this.hintDir, "watch-hints.jsonl"), JSON.stringify({ repo: "o/r", at, numbers: [node.number], event: "pull_request", delivery: `d${this.next}` }) + "\n", { flag: "a" });
    }
  }

  hintDir = "";


  private charge(label: string, points = 0): void {
    this.outcome.points += points;
    this.outcome.perHour[Math.min(hours(this.script) - 1, Math.floor((this.now - this.script.startMs) / 3_600_000))]! += points;
    this.outcome.calls[label] = (this.outcome.calls[label] ?? 0) + 1;
    this.outcome.cost[label] = (this.outcome.cost[label] ?? 0) + points;
  }

  graphql(query: string, q: string, ids: string[]): GraphqlReply {
    const reviews = q.includes("review-requested");

    if (query === this.probe) {
      this.charge("probe", queryCost(query));

      return { data: { search: { nodes: reviews ? [] : this.nodes.map((n) => ({ url: n.url, updatedAt: n.updatedAt, commits: { nodes: [{ commit: { statusCheckRollup: rollupOf(n) } }] } })) } } };
    }

    if (query.includes("recent:search")) {
      this.charge("search", queryCost(query));

      return { data: { search: { nodes: this.nodes.map((n) => ({ id: n.id })) }, recent: { nodes: [] } } };
    }

    if (query === this.detail) {
      this.charge("details", queryCost(query, ids.length));

      return { data: { nodes: ids.map((id) => this.nodes.find((n) => n.id === id)) } };
    }

    this.charge("reviews", queryCost(query));

    return { data: { search: { nodes: [] } } };
  }

  notifications(inm: string | undefined): string {
    const etag = `"v${this.version}"`;

    if (inm === etag) {
      this.charge("notifs-304");

      return `HTTP/2.0 304 Not Modified\nx-poll-interval: ${this.script.pollSeconds}\netag: ${etag}\n\n`;
    }

    this.charge("notifs-200");
    const body = this.feed.map((n) => ({ updated_at: n.updated_at, subject: { url: `https://api.github.com/repos/${n.repo}/pulls/${n.number}` }, repository: { full_name: n.repo } }));
    this.feed = [];

    return `HTTP/2.0 200 OK\nx-poll-interval: ${this.script.pollSeconds}\netag: ${etag}\n\n${JSON.stringify(body)}`;
  }

  user(): string {
    this.charge("user");

    return "me\n";
  }
}

const rollupOf = (n: PrNode) => {
  const rollup = n.commits.nodes[0]?.commit.statusCheckRollup;

  return rollup ? { state: rollup.state } : null;
};

const ok = (stdout: string): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

/** The `gh` runner over the world. */
function runnerOf(world: World) {
  return (cmd: string[]): RunResult => {
    const arg = (prefix: string) => cmd.flatMap((c) => (c.startsWith(prefix) ? [c.slice(prefix.length)] : []));

    if (cmd[2] === "graphql") return ok(JSON.stringify(world.graphql(arg("query=")[0] ?? "", arg("q=")[0] ?? "", arg("ids[]="))));

    if (cmd[2] === "user") return ok(world.user());

    if (cmd.includes("--include")) return ok(world.notifications(arg("If-None-Match: ")[0]));

    return { ok: false, code: 1, stdout: "", stderr: `unscripted: ${cmd.join(" ")}` };
  };
}

/** Replay the day through `refreshPrList`. */
export async function replayDay(script: DayScript): Promise<Outcome> {
  const read = (name: string) => JSON.parse(readFileSync(join(FIXTURES, name), "utf8"));
  const recorded = read("prlist-read.json");
  const nodes: PrNode[] = JSON.parse(recorded.prs[0].details[0].replies[0].stdout).data.nodes;
  const root = mkdtempSync(join(tmpdir(), "prlist-points-"));
  const saved = { root: process.env.OVERBRIDGE_ROOT, none: process.env.OVERBRIDGE_NO_SERVER };

  process.env.OVERBRIDGE_ROOT = root;
  process.env.OVERBRIDGE_NO_SERVER = "1";

  try {
    const { metaDir } = await import("../src/paths");
    const { PROBE_QUERY } = await import("../src/prlist-probe");
    const { refreshPrList } = await import("../src/prlist-refresh");
    const { PRLIST_TTL_MS } = await import("../src/server");

    writeFileSync(join(root, "config.yml"), "watch:\n  enabled: true\n  webhooks:\n    enabled: true\n");
    mkdirSync(metaDir(), { recursive: true });

    const world = new World(script, recorded.text.detailQuery, nodes, PROBE_QUERY);
    world.hintDir = metaDir();
    const run = runnerOf(world);
    const readAt = { prs: -Infinity, reviews: -Infinity };

    for (let t = 0; t < script.durationMs; t += script.tickMs) {
      const now = script.startMs + t;
      world.advance(now);

      for (const kind of ["prs", "reviews"] as const) {
        if (now - readAt[kind] < PRLIST_TTL_MS) continue;

        await refreshPrList(kind, now, run);
        readAt[kind] = now;
      }
    }

    return world.outcome;
  } finally {
    for (const [k, v] of [["OVERBRIDGE_ROOT", saved.root], ["OVERBRIDGE_NO_SERVER", saved.none]] as const) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }

    rmSync(root, { recursive: true, force: true });
  }
}

export const loadScript = (): DayScript => JSON.parse(readFileSync(join(FIXTURES, "prlist-day.json"), "utf8"));

if (import.meta.main) {
  const script = loadScript();
  const out = await replayDay(script);
  const perHour = out.points / hours(script);

  console.log(JSON.stringify({ path: "ts", points: out.points, pointsPerHour: perHour, calls: out.calls, cost: out.cost }));
}
