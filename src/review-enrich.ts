import { type FindingOutcome, foldHistory, type HistoryRecord, type ReviewerTally, type ReviewRecord, type ReviewTrigger, type SubagentRow } from "./history";
import type { PriceTable } from "./prices";
import type { WsReview } from "./review-metrics";

/**
 * Backfill, at read time, from the workspace's other history records: what `review aggregate` could not know when it wrote a panel (or
 * could not write at all, for a record from before this was kept). Subagent runs give each reviewer's queue wait, tokens and cost; the
 * Skill calls before the panel give its trigger. Nothing is written back, and a field the record already has is never replaced, so the
 * result is the same every time it is read and a record written with full data passes through unchanged.
 */

/** A reviewer's result file and its subagent's stop are within this long of each other. */
const MATCH_WINDOW_MS = 20_000;

/** A panel's subagents all stopped this long before its aggregate at the most: how far back a record with no start time looks. */
export const PANEL_LOOKBACK_MS = 45 * 60_000;

/** The Skill call that started a panel is within this long before its aggregate. */
const TRIGGER_LOOKBACK_MS = 3 * 3_600_000;

const TRIGGER_SKILLS = new Map<string, ReviewTrigger>([["ship-pr", "ship-pr"], ["review-pr", "review-pr"], ["mob-review", "manual"]]);

/** The trigger a recent Skill call names: the newest of `ship-pr`, `review-pr` or `mob-review` before the panel. `ship-pr` and `review-pr` call `mob-review`, so they win over it. */
export function triggerFrom(records: readonly HistoryRecord[], at: number): ReviewTrigger | undefined {
  const calls = records.flatMap((r) => (r.kind === "claude" && r.event === "PreToolUse" && r.tool === "Skill" && r.label && r.at <= at && r.at >= at - TRIGGER_LOOKBACK_MS ? [{ at: r.at, label: r.label.replace(/^[^:]+:/, "") }] : []));
  const named = calls.filter((c) => TRIGGER_SKILLS.has(c.label)).toSorted((a, b) => b.at - a.at);
  const outer = named.find((c) => c.label !== "mob-review") ?? named[0];

  return outer ? TRIGGER_SKILLS.get(outer.label) : undefined;
}

const tokensOf = (r: SubagentRow): number | undefined => (r.usage ? r.usage.input + r.usage.cacheCreate + r.usage.cacheRead + r.usage.output : undefined);

/** The panel's subagents: those that stopped inside its window, with the ones that have a start time first. */
function panelAgents(record: ReviewRecord, agents: readonly SubagentRow[]): SubagentRow[] {
  const from = record.startedAt !== undefined ? record.startedAt - 5000 : record.at - PANEL_LOOKBACK_MS;

  return agents.filter((a) => a.end >= from && a.end <= record.at + 5000);
}

/** One reviewer's fields from the subagent whose stop matches its result file. A reviewer with its own value keeps it. */
function enrichReviewer(t: ReviewerTally, agent: SubagentRow | undefined, planAt: number | undefined): ReviewerTally {
  if (!agent) return t;
  const out: ReviewerTally = { ...t };
  const tokens = tokensOf(agent);

  if (out.tokens === undefined && tokens !== undefined) out.tokens = tokens;

  if (out.costUsd === undefined && agent.costUsd !== undefined) out.costUsd = agent.costUsd;

  if (out.queueMs === undefined && agent.start !== undefined && planAt !== undefined && agent.start >= planAt) out.queueMs = agent.start - planAt;

  return out;
}

/**
 * The record with what the workspace's records add. Reviewers with a result time are matched one to one to the subagent that stopped
 * nearest it (within `MATCH_WINDOW_MS`); a record with no reviewer times gets only panel-level fields.
 */
export function enrichReview(record: ReviewRecord, all: readonly HistoryRecord[], prices?: PriceTable): ReviewRecord {
  const agents = foldHistory(all.filter((r) => r.kind !== "review"), undefined, prices).subagents;
  const panel = panelAgents(record, agents);
  const out: ReviewRecord = { ...record, reviewers: [...record.reviewers] };
  let changed = false;

  if (out.trigger === undefined) {
    const trigger = triggerFrom(all, record.at);

    if (trigger) {
      out.trigger = trigger;
      changed = true;
    }
  }

  // a record from before the plan's start was kept: the earliest subagent start of the panel stands in
  if (out.startedAt === undefined) {
    const starts = panel.flatMap((a) => (a.start === undefined ? [] : [a.start]));

    if (starts.length >= 2) {
      out.startedAt = Math.min(...starts);
      out.wallMs = Math.max(0, record.at - out.startedAt);
      changed = true;
    }
  }

  if (matchReviewers(out, panel)) changed = true;

  // only the reviewers matched to a subagent count: other subagents that stopped in the window are not this panel's
  const costs = out.reviewers.flatMap((t) => (t.costUsd === undefined ? [] : [t.costUsd]));

  if (out.costUsd === undefined && costs.length > 0) {
    out.costUsd = costs.reduce((x, y) => x + y, 0);
    changed = true;
  }

  if (changed) out.derived = true;

  return out;
}

/** Matches each reviewer with an end time to the nearest unclaimed panel subagent and enriches it in place; true when any changed. */
function matchReviewers(out: ReviewRecord, panel: readonly SubagentRow[]): boolean {
  let changed = false;
  const free = new Set(panel);
  const byEnd = out.reviewers.map((t, i) => ({ t, i })).filter((x) => x.t.endedAt !== undefined).toSorted((a, b) => a.t.endedAt! - b.t.endedAt!);

  for (const { t, i } of byEnd) {
    const best = [...free]
      .flatMap((a) => {
        const gap = Math.abs(a.end - t.endedAt!);

        return gap <= MATCH_WINDOW_MS ? [{ a, gap }] : [];
      })
      .toSorted((x, y) => x.gap - y.gap)[0]?.a;

    if (best) {
      free.delete(best);
      const next = enrichReviewer(t, best, out.startedAt);

      if (next !== t) {
        out.reviewers[i] = next;
        changed = true;
      }
    }
  }

  return changed;
}

/** The record with its findings' outcomes replaced by the newest `review-outcome` for each id. */
export function applyOutcomes(record: ReviewRecord, all: readonly HistoryRecord[]): ReviewRecord {
  if (record.run === undefined) return record;
  const latest = new Map<string, FindingOutcome>();

  for (const r of all.toSorted((a, b) => a.at - b.at)) {
    if (r.kind === "review-outcome" && r.run === record.run && r.at >= record.at) for (const o of r.outcomes) latest.set(o.id, o.outcome);
  }

  if (latest.size === 0) return record;

  return { ...record, reviewers: record.reviewers.map((t) => (t.findings ? { ...t, findings: t.findings.map((f) => ({ ...f, outcome: latest.get(f.id) ?? f.outcome })) } : t)) };
}

/** A workspace's review records, each enriched from the workspace's records and updated with the outcomes recorded since. */
export function panelsOf(ws: string, records: readonly HistoryRecord[], prices?: PriceTable): WsReview[] {
  return records.flatMap((r) => (r.kind === "review" ? [{ ws, record: applyOutcomes(enrichReview(r, records, prices), records) }] : []));
}
