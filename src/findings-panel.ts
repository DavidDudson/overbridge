import type { Aggregate, Finding } from "./review-aggregate";
import { parseResult } from "./review-aggregate";
import { type Disposition, FINDING_SEVERITIES, type StoredFinding, sourceOfReviewer } from "./findings";

/** What a panel's aggregate leaves in the findings store: every finding of every reviewer, full text included, the dropped ones too. */

export interface PanelMeta {
  ws: string;
  repo?: string;
  pr?: number;
  branch?: string;
  run?: string;
}

/** How the aggregate's own filters disposed of a finding it dropped, as a disposition; none for a kept (open) one. */
interface Auto {
  reason: "duplicate" | "nitpick-style";
  note: string;
}

const autoOf = (outcome: string): Auto | undefined => {
  switch (outcome) {
    case "duplicate":
      return { reason: "duplicate", note: "dropped by the aggregate: a persona already raised it nearby" };
    case "copilot-duplicate":
      return { reason: "duplicate", note: "dropped by the aggregate: Copilot already commented on these lines" };
    case "style-dropped":
      return { reason: "nitpick-style", note: "dropped by the aggregate: a style nit on someone else's code" };
    default:
      return undefined;
  }
};

const recommendationOf = (f: Finding) => [f.detail, f.suggestion ? `Suggestion: ${f.suggestion}` : ""].filter(Boolean).join("\n\n") || f.summary;

/**
 * The records for one aggregated panel. `outputs` are the persona files (their full text lives only there); `agg` names each finding's id and outcome.
 * An unparsed file or a finding the tally does not list is skipped.
 */
export function panelRecords(agg: Pick<Aggregate, "tally">, outputs: readonly { file: string; text: string }[], meta: PanelMeta, now: number): (StoredFinding | Disposition)[] {
  const full = new Map<string, Finding>();

  for (const o of outputs) {
    const { result } = parseResult(o.file, o.text);

    for (const f of result?.findings ?? []) full.set(`${result!.name}\0${f.severity}\0${f.file}\0${f.line}`, f);
  }

  const out: (StoredFinding | Disposition)[] = [];

  for (const t of agg.tally) {
    for (const r of t.findings ?? []) {
      const f = full.get(`${t.name}\0${r.severity}\0${r.file}\0${r.line}`);

      if (!f) continue;

      const stored: StoredFinding = {
        kind: "finding",
        id: r.id,
        at: now,
        ws: meta.ws,
        source: sourceOfReviewer(t.name),
        reviewer: t.name,
        file: r.file,
        line: r.line,
        severity: FINDING_SEVERITIES.find((x) => x === r.severity) ?? "unrated",
        category: r.category,
        summary: f.summary.replace(/\s+/g, " ").trim().slice(0, 300),
        recommendation: recommendationOf(f),
      };

      if (meta.repo) stored.repo = meta.repo;

      if (meta.pr !== undefined) stored.pr = meta.pr;

      if (meta.branch) stored.branch = meta.branch;

      if (meta.run) stored.run = meta.run;
      out.push(stored);
      const auto = autoOf(r.outcome);

      if (auto) out.push({ kind: "disposition", at: now, ws: meta.ws, id: r.id, outcome: "not-actioned", reason: auto.reason, note: auto.note, by: "aggregate" });
    }
  }

  return out;
}
