/**
 * The GUI's view models, built from what the server already holds. The shapes are the Rust types of
 * `crates/ob-proto/src/gui.rs` (schemas in `proto/schemas/gui-*.schema.json`, fixtures in `proto/fixtures/gui`).
 * Pure and type-only imports: no I/O, so the hook and the guard never load more because of it.
 */
import type { AgentRecord, TurnSummary } from "./agent-state";
import type { FindingsStats } from "./findings";
import type { IdleWorkspace } from "./idle-workspaces";
import type { LocalReviewRow } from "./local-review";
import type { PrRow } from "./pr-rows";
import type { RequestRecord } from "./request-store";
import type { State } from "./state";
import type { RingTurn } from "./turn-snapshot";
import type { TopCache } from "./top";
import type { WorklistCache } from "./worklist-data";

/** Bumped when a model field is renamed, removed or retyped; a new field keeps it. */
export const GUI_SCHEMA_VERSION = 1;

export type GuiCompat = "match" | "server-newer" | "server-older";

/** What a client built for `GUI_SCHEMA_VERSION` makes of the version in a server's first event. */
export const guiCompat = (server: number): GuiCompat => (server === GUI_SCHEMA_VERSION ? "match" : server > GUI_SCHEMA_VERSION ? "server-newer" : "server-older");

/** The first frame of every event stream: the schema version, before any `changed`. */
export const helloFrame = (): string => `event: hello\ndata: ${JSON.stringify({ schemaVersion: GUI_SCHEMA_VERSION })}\n\n`;

const agentFile = (a: AgentRecord) => ({ state: a.state, since: a.since, reason: a.reason, tool: a.tool, goal: a.goal, action: a.action, actionSince: a.actionSince });

export const agentModel = (ws: string, agent: AgentRecord, turn?: TurnSummary) => ({ ws, agent: agentFile(agent), turn });

export function sidebarModel(state: State, agents: Readonly<Record<string, AgentRecord | undefined>>, turns: Readonly<Record<string, TurnSummary | undefined>>) {
  return {
    workspaces: Object.entries(state.workspaces).map(([ws, w]) => ({
      ws,
      agent: agentFile(agents[ws] ?? { state: "empty", agents: 0 }),
      turn: turns[ws],
      repos: Object.entries(w.repos).map(([repo, c]) => ({ repo, branch: c.branch, pr: c.pr })),
      iceboxed: w.iceboxed !== undefined,
      blocked: w.iceboxed?.blocked !== undefined,
    })),
  };
}

export function topModel(ws: string, cache: TopCache) {
  return {
    ws,
    at: cache.at,
    headline: cache.headline,
    title: cache.title,
    links: cache.links.map((l) => ({
      label: l.label,
      url: l.url,
      status: l.status,
      item: l.item,
      pr: l.pr && {
        repo: l.pr.repo,
        number: l.pr.number,
        title: l.pr.title,
        draft: l.pr.draft,
        stack: l.pr.stack,
        layer: l.pr.layer,
        decision: l.pr.decision,
        humanThreads: l.pr.humanThreads,
        behind: l.pr.behind,
        checksPending: l.pr.checksPending,
      },
    })),
    buttons: Object.entries(cache.buttons ?? {}).map(([key, b]) => ({ key, text: b.text, color: b.color })),
    message: cache.message,
  };
}

export const worklistModel = (cache: WorklistCache) => ({
  at: cache.at,
  rows: cache.rows.map((r) => ({
    repo: r.repo,
    repos: r.repos,
    id: r.id,
    title: r.title,
    url: r.url,
    status: r.status,
    labels: r.labels,
    blockedBy: r.blockedBy,
    parent: r.parent,
    epic: r.epic,
    epicTitle: r.epicTitle,
    priority: r.priority,
    type: r.type,
    updatedAt: r.updatedAt,
  })),
  notes: cache.notes,
});

export const prsModel = (kind: "prs" | "reviews", at: number, rows: readonly PrRow[]) => ({
  kind,
  at,
  rows: rows.map((r) => ({
    repo: r.repo,
    number: r.number,
    title: r.title,
    url: r.url,
    author: r.author,
    draft: r.draft,
    updatedAt: r.updatedAt,
    mergeable: r.mergeable,
    mergeState: r.mergeState,
    humanThreads: r.humanThreads,
    botThreads: r.botThreads,
    branch: r.branch,
    base: r.base,
    reviewRequested: r.reviewRequested,
    queued: r.queued,
    autoMerge: r.autoMerge,
    merged: r.merged,
    ci: r.ci,
    failing: r.failing,
    decision: r.decision,
  })),
});

export const statsModel = (at: number, idleDays: number, idle: readonly IdleWorkspace[], findings: FindingsStats) => ({
  at,
  idleDays,
  idle: idle.map((w) => ({ ws: w.ws, idleDays: w.idleDays })),
  findings: { total: findings.total, crossSource: findings.crossSource, sources: findings.sources, reviewers: findings.reviewers, categories: findings.categories, reasons: findings.reasons },
});

export const turnsModel = (ws: string, ring: readonly RingTurn[]) => ({
  ws,
  turns: ring.map((t) => ({ at: t.at, endedAt: t.endedAt, prompt: t.prompt, files: (t.files ?? []).map((f) => ({ repo: f.repo, path: f.path, added: f.added, deleted: f.deleted })) })),
});

/** The requests that wait on the user (`waitingRows`), as the inbox lists them. */
export const requestsModel = (rows: readonly RequestRecord[]) => ({
  rows: rows.map((r) => ({
    id: r.id,
    ws: r.ws,
    argv: r.argv,
    cwd: r.cwd,
    why: r.why,
    tainted: r.tainted,
    taint: r.taint,
    createdAt: r.createdAt,
    expiresAt: r.expiresAt,
    status: r.status,
    digest: r.digest,
    kind: r.kind,
  })),
});

export const reviewModel = (rows: readonly LocalReviewRow[]) => ({
  rows: rows.map((r) => ({ ws: r.ws, summary: r.summary, since: r.since, claims: r.claims, iceboxed: r.iceboxed, risks: r.risks })),
});
