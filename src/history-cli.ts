import { callLines, callRows, callView, isCallView } from "./call-stats";
import { checkPressure, runSpans } from "./check-pressure";
import { type HistoryStore, historyStore, mergeSummaries, summarize } from "./history";
import { reviewRecords } from "./review-run";
import { statsReport } from "./review-metrics";
import { denialRows } from "./denial";
import { cycleLines, denialTableLines, pressureLines, prLines, topSkillTokens } from "./history-report";
import { formatTokens } from "./history-report";
import { formatUsd } from "./prices";
import { cycleRow, prRows } from "./pr-stats";
import { defaultViewDeps, idleFromState, rootPerf } from "./perf-deps";
import type { ViewDeps } from "./history-report";

export interface HistoryReportOptions {
  by?: "prs" | "skills" | "queue" | string | undefined;
  idle: boolean;
  json: boolean;
  ws?: string | undefined;
  windowMs?: number | undefined;
}

/** `overbridge history --by prs|skills|queue|patterns|output|retries|repl|chains|failures` and `--idle`: the sections that need more than one workspace's summary. Pure over its injected inputs. */
export function historyReport(o: HistoryReportOptions, store: HistoryStore = historyStore(), deps: ViewDeps = defaultViewDeps(), now = Date.now(), idleDays = rootPerf().idleDays): string {
  const since = o.windowMs === undefined ? 0 : now - o.windowMs;
  const names = o.ws ? [o.ws] : store.workspaces();
  const all = names.map((ws) => ({ ws, records: store.read(ws, since) }));

  if (o.idle) {
    const idle = idleFromState(store, now, idleDays);

    return o.json ? JSON.stringify(idle, null, 2) : idle.length ? idle.map((w) => `${w.ws}: idle ${w.idleDays}d${w.lastTurnAt === undefined ? " (never had a turn)" : ""}`).join("\n") : `no claim idle for ${idleDays}+ days`;
  }

  if (isCallView(o.by)) {
    const rows = all.flatMap(({ ws, records }) => callRows(ws, records));

    return o.json ? JSON.stringify(callView(o.by, rows), null, 2) : callLines(o.by, rows).join("\n");
  }

  if (o.by === "prs") {
    const prs = all.flatMap(({ ws, records }) => prRows(ws, records, deps.links?.(ws), deps.prices)).filter((p) => p.turns > 0 || p.checkReruns > 0 || o.windowMs === undefined);
    const cycles = all.flatMap(({ ws }) => cycleRow(deps.links?.(ws)) ?? []);

    if (o.json) return JSON.stringify({ prs, cycles }, null, 2);

    return [...(prs.length ? prLines(prs) : ["no PRs linked yet: they appear after `overbridge stats export` or a workspace removal reads them"]), ...(cycles.length ? ["", "cycle time per item:", ...cycleLines(cycles)] : [])].join("\n");
  }

  if (o.by === "skills") {
    const total = mergeSummaries(all.map(({ records }) => summarize(records, undefined, deps.prices)));
    const skills = topSkillTokens(total);

    if (o.json) return JSON.stringify(skills.map(([name, k]) => ({ name, ...k })), null, 2);

    return skills.length ? skills.map(([name, k]) => `${name.padEnd(30)} ${String(k.turns).padStart(4)} turns ${formatTokens(k.tokens).padStart(8)} tokens, output ${formatTokens(k.output)}, cost ${k.priced ? formatUsd(k.usd) : "n/a"}`).join("\n") : "no skill tokens yet";
  }

  if (o.by === "reviews") {
    const records = names.flatMap((ws) => reviewRecords(store, since).filter((r) => r.ws === ws));
    const days = o.windowMs === undefined ? 0 : Math.round(o.windowMs / 86_400_000);

    return statsReport(records, days, { since }, o.json);
  }

  if (o.by === "denials") {
    const rows = denialRows(all, 0);

    if (o.json) return JSON.stringify(rows, null, 2);

    return rows.length ? denialTableLines(rows, now).join("\n") : "no denied tool calls yet";
  }

  const pressure = checkPressure(all.flatMap(({ ws, records }) => runSpans(ws, records)), { maxParallel: deps.maxParallel });

  return o.json ? JSON.stringify(pressure, null, 2) : pressure.runs ? pressureLines(pressure).join("\n") : "no check runs yet";
}
