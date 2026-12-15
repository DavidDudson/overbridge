import { blockedCalls, blockedLines, blockedTallies } from "./blocked-stats";
import { hookLines, hookRecords, hookRows, missingPre, sumMissing, worstOffenders } from "./hook-stats";
import { shadowSummary } from "./shadow-stats";
import { readShadowEvidence } from "./shadow-stats-run";
import { hookTimingStore } from "./hook-timing";
import { jobHistoryStore } from "./job-record";
import { jobLines, jobRecords, jobRows } from "./job-stats";
import { cacheLines, cacheTallies } from "./cache-stats";
import { callLines, callRows, callView, isCallView } from "./call-stats";
import { addedText, contextLines, contextView } from "./context-stats";
import { type Criteria, filterCalls, isEmptyCriteria } from "./call-filter";
import { formatDuration } from "./check-estimate";
import { CallTool, recentCalls } from "./recent-calls";
import { checkPressure, runSpans } from "./check-pressure";
import { type HistoryStore, historyStore, mergeSummaries, summarize } from "./history";
import { reviewRecords } from "./review-run";
import { statsReport } from "./review-metrics";
import { denialRows } from "./denial";
import { errorRows, errorTableLines } from "./engine-error-stats";
import { cycleLines, denialTableLines, pressureLines, prLines, topSkillTokens } from "./history-report";
import { formatTokens } from "./history-report";
import { formatUsd } from "./prices";
import { cycleRow, prRows } from "./pr-stats";
import { defaultViewDeps, idleFromState, rootPerf } from "./perf-deps";
import type { ViewDeps } from "./history-report";
import { limitLines, limitSummary, machineLines, NO_MACHINE_SAMPLES, usageLine } from "./perf-usage";
import { emptySeries, gapMsFor, hasLimits, limitsView, machineView, usageRows } from "./usage-stats";

export interface HistoryReportOptions {
  by?: "prs" | "skills" | "queue" | string | undefined;
  idle: boolean;
  json: boolean;
  ws?: string | undefined;
  windowMs?: number | undefined;
  /** `--by calls`: which tool's calls, "Bash", "REPL" or "all". */
  tool?: CallTool | undefined;
  /** `--by calls`: what to keep. */
  criteria?: Criteria | undefined;
}

/** Slowest hook runs `--by hooks` lists. */
const HOOKS_OFFENDERS = 10;

/** Newest calls the text of `--by calls` lists; `--json` lists every one that matched. */
const CALLS_TEXT_LIMIT = 200;

const callResult = (c: { end?: number | undefined; failed: boolean }) => (c.end === undefined ? "running" : c.failed ? "failed" : "ok");

/** `overbridge history --by prs|skills|queue|patterns|output|retries|repl|chains|failures|scripts|gates|cache|blocked` and `--idle`: the sections that need more than one workspace's summary. Pure over its injected inputs. */
export function historyReport(o: HistoryReportOptions, store: HistoryStore = historyStore(), deps: ViewDeps = defaultViewDeps(), now = Date.now(), idleDays = rootPerf().idleDays): string {
  const since = o.windowMs === undefined ? 0 : now - o.windowMs;
  const names = o.ws ? [o.ws] : store.workspaces();
  const all = names.map((ws) => ({ ws, records: store.read(ws, since) }));

  if (o.idle) {
    const idle = idleFromState(store, now, idleDays);

    return o.json ? JSON.stringify(idle, null, 2) : idle.length ? idle.map((w) => `${w.ws}: idle ${w.idleDays}d${w.lastTurnAt === undefined ? " (never had a turn)" : ""}`).join("\n") : `no claim idle for ${idleDays}+ days`;
  }

  if (o.by === "calls") {
    const criteria = o.criteria ?? {};
    const tool = o.tool ?? CallTool.All;
    const read = recentCalls(store, tool, since, now, Number.MAX_SAFE_INTEGER).filter((c) => o.ws === undefined || c.ws === o.ws);
    const kept = filterCalls(read, criteria);

    if (o.json) return JSON.stringify(kept, null, 2);

    const shown = kept.slice(0, CALLS_TEXT_LIMIT);
    const head = `${kept.length} of ${read.length} ${tool === CallTool.All ? "tool" : tool} calls${isEmptyCriteria(criteria) ? "" : " match"}${kept.length > shown.length ? `, newest ${shown.length}` : ""}`;

    return [head, ...shown.map((c) => `  ${formatDuration(now - c.start).padStart(5)} ago  ${c.ws.slice(0, 24).padEnd(24)} ${c.tool.padEnd(8)} ${callResult(c).padEnd(7)} ${(c.end === undefined ? "-" : formatDuration(c.end - c.start)).padStart(6)} ${c.out === undefined ? "".padStart(7) : `${c.out + (c.err ?? 0)}ch`.padStart(7)} ${addedText(c.ctx).padStart(7)}  ${c.label ?? c.tool}`)].join("\n");
  }

  if (o.by === "context") {
    const view = contextView(all);

    return o.json ? JSON.stringify(view, null, 2) : contextLines(view).join("\n");
  }

  if (o.by === "cache") {
    const records = all.flatMap(({ records }) => records);

    return o.json ? JSON.stringify(cacheTallies(records), null, 2) : cacheLines(records).join("\n");
  }

  if (o.by === "hooks") {
    const timing = hookTimingStore();
    const hooks = (o.ws ? [o.ws] : timing.workspaces()).flatMap((ws) => hookRecords(ws, timing.read(ws, since)));
    const rows = hookRows(hooks);
    const offenders = worstOffenders(hooks, HOOKS_OFFENDERS);
    const missing = sumMissing(all.map(({ records }) => missingPre(records, since)));
    const evidence = readShadowEvidence();
    const shadow = shadowSummary(evidence.records, evidence.runs);

    return o.json ? JSON.stringify({ rows, offenders, missingPre: missing, shadow }, null, 2) : hookLines(rows, offenders, missing, shadow).join("\n");
  }

  if (o.by === "jobs") {
    const jobs = jobHistoryStore();
    const rows = jobRows((o.ws ? [o.ws] : jobs.workspaces()).flatMap((ws) => jobRecords(jobs.read(ws, since))), o.windowMs);

    return o.json ? JSON.stringify(rows, null, 2) : jobLines(rows).join("\n");
  }

  if (o.by === "blocked") {
    const calls = all.flatMap(({ ws, records }) => blockedCalls(ws, records));

    return o.json ? JSON.stringify(blockedTallies(calls), null, 2) : blockedLines(calls).join("\n");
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
    const records = reviewRecords(store, since, deps.prices, names);
    const days = o.windowMs === undefined ? 30 : Math.round(o.windowMs / 86_400_000);

    return statsReport(records, days, { since }, o.json);
  }

  if (o.by === "usage" || o.by === "machine") {
    const series = deps.usage?.series() ?? emptySeries();
    const gapMs = deps.usage?.gapMs ?? gapMsFor(60);

    if (o.by === "machine") {
      const view = machineView(series, since, now, gapMs);
      const limits = limitsView(series, since, now, gapMs, deps.usage?.workingHours);

      if (o.json) return JSON.stringify(view || hasLimits(limits) ? { ...view, limits: hasLimits(limits) ? limits : undefined } : null, null, 2);

      if (view) return machineLines(view, 40, now, limits).join("\n");

      return hasLimits(limits) ? [NO_MACHINE_SAMPLES, "", ...limitLines(limits, 40, now)].join("\n") : NO_MACHINE_SAMPLES;
    }

    const rows = usageRows(series, since, now, gapMs).filter((r) => o.ws === undefined || r.ws === o.ws);
    const limits = limitsView(series, since, now, gapMs, deps.usage?.workingHours);

    if (o.json) return JSON.stringify(rows, null, 2);

    return rows.length ? [`${"workspace".padEnd(26)} ${"mem".padStart(6)} ${"avg".padStart(6)} ${"p95".padStart(6)} ${"max".padStart(6)}  ${"cpu".padStart(5)} ${"avg".padStart(5)} ${"max".padStart(5)}  ${"procs".padStart(5)}`, ...rows.map(usageLine), ...(o.ws === undefined && limitSummary(limits) ? ["", limitSummary(limits)] : [])].join("\n") : "no usage samples yet";
  }

  if (o.by === "errors") {
    const rows = errorRows(deps.errors?.() ?? [], since);

    if (o.json) return JSON.stringify(rows.map(({ stack: _stack, ...row }) => row), null, 2);

    return rows.length ? errorTableLines(rows, now).join("\n") : "no internal errors recorded";
  }

  if (o.by === "denials") {
    const rows = denialRows(all, 0);

    if (o.json) return JSON.stringify(rows, null, 2);

    return rows.length ? denialTableLines(rows, now).join("\n") : "no denied tool calls yet";
  }

  const pressure = checkPressure(all.flatMap(({ ws, records }) => runSpans(ws, records)), { maxParallel: deps.maxParallel });

  return o.json ? JSON.stringify(pressure, null, 2) : pressure.runs ? pressureLines(pressure).join("\n") : "no check runs yet";
}