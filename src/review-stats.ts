import type { ReviewRecord, SeverityCounts } from "./history";

/** What each mob-review reviewer found over a window, from the `review` records in each workspace's history. Pure: records in, rows out. */

/** A panel that actually reviewed the tree: a reused mark or a skipped run says nothing about the reviewers. */
export const ranPanel = (r: Pick<ReviewRecord, "status">): boolean => r.status !== "mark-reused" && r.status !== "skipped";

interface ReviewerRow {
  name: string;
  /** Panels it ran in. */
  runs: number;
  /** Runs where it said the diff was in its lane. */
  inScopeRuns: number;
  /** Runs with at least one finding. */
  hits: number;
  found: SeverityCounts;
  kept: SeverityCounts;
  /** Panels whose guard left it out. */
  skipped: number;
  /** Panels where it was chosen and returned nothing usable, or timed out. */
  failed: number;
}

export interface ReviewStats {
  panels: number;
  /** Runs that found the tree already marked reviewed, and runs that failed outright: counted apart, never a panel. */
  reused: number;
  failedPanels: number;
  /** Reviewers per panel, `code-review` included. */
  meanPanelSize: number;
  rows: ReviewerRow[];
}

const zero = (): SeverityCounts => ({ changeRequested: 0, nit: 0, future: 0 });

const add = (a: SeverityCounts, b: SeverityCounts): SeverityCounts => ({ changeRequested: a.changeRequested + b.changeRequested, nit: a.nit + b.nit, future: a.future + b.future });

const total = (c: SeverityCounts) => c.changeRequested + c.nit + c.future;

/** The newest record per reviewed tree (a rerun replaces the earlier aggregate), then counts per reviewer, most runs first. */
export function reviewStats(all: readonly ReviewRecord[]): ReviewStats {
  const records = all.filter(ranPanel);
  const reused = all.filter((r) => r.status === "mark-reused").length;
  const latest = [...new Map(records.toSorted((a, b) => a.at - b.at).map((r, i) => [r.tree ? `${r.repo ?? ""}:${r.tree}` : `#${i}`, r])).values()];
  const byName = new Map<string, ReviewerRow>();
  const row = (name: string): ReviewerRow => byName.get(name) ?? { name, runs: 0, inScopeRuns: 0, hits: 0, found: zero(), kept: zero(), skipped: 0, failed: 0 };

  for (const r of latest) {
    for (const t of r.reviewers) {
      const cur = row(t.name);

      if (t.status === "failed" || t.status === "timed-out") {
        byName.set(t.name, { ...cur, failed: cur.failed + 1 });
        continue;
      }

      byName.set(t.name, { ...cur, runs: cur.runs + 1, inScopeRuns: cur.inScopeRuns + (t.inScope ? 1 : 0), hits: cur.hits + (total(t.found) > 0 ? 1 : 0), found: add(cur.found, t.found), kept: add(cur.kept, t.kept) });
    }

    for (const name of r.skipped) {
      const cur = row(name);
      byName.set(name, { ...cur, skipped: cur.skipped + 1 });
    }
  }

  const sizes = latest.map((r) => r.reviewers.length);

  return {
    panels: latest.length,
    reused,
    failedPanels: latest.filter((r) => r.status === "failed" || r.status === "timed-out").length,
    meanPanelSize: sizes.length ? sizes.reduce((a, b) => a + b, 0) / sizes.length : 0,
    rows: [...byName.values()].toSorted((a, b) => b.runs - a.runs || a.name.localeCompare(b.name)),
  };
}
