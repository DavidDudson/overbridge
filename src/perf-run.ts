import { Action, Keyset, legendOf, moveSelection, resolve } from "./keys";
import type { RepoSummary, Summary } from "./history";
import { DENIAL_SORTS, type DenialRow, type DenialSort, sortDenials } from "./denial";
import { stageLabel, type StageTally } from "./stage-stats";
import { activeMs, type CommandRow, checkTotals, duration, emptySummary, pct, rankedRepos, formatTokens, topGroups, WINDOWS, type WorkspaceSummary } from "./history-report";
import { emptyPressure } from "./check-pressure";
import { cacheHitRate } from "./usage";
import { costLabel } from "./prices";
import { computePerf, loadPerf, type PerfViews, readPerfCache } from "./perf-cache";
import { serverRefreshPerf } from "./server-client";
import { PERF_TAB } from "./sidebar";
import { subscribeEvents } from "./events-client";
import { filterChoices, filterOf, nextFilter, stateOf, renderMobReview, REVIEW_SORTS, type ReviewSort, reviewerList, runList } from "./perf-review";
import type { ReviewerMetrics, WsReview } from "./review-metrics";
import { COMMAND_SORTS, COMMAND_SOURCES, type CommandSort, type CommandSource, dashboardMaxOffset, dashboardLines, listCommands, nextOf, nextView, renderCommands, renderDashboard, renderDenials, SESSIONS_CHROME, type View, VIEW_CHROME } from "./perf-views";
import { createPainter, readView, shouldPoll } from "./mux-view";
import { PROC_SORTS, procRows, type ProcRow, ProcSort, renderProcs } from "./perf-procs";
import type { UsageSnapshot } from "./proc-usage";
import { sampleUsage } from "./usage-sample";
import { freshUsage, readUsage } from "./usage-file";
import { bold, boxBottom, boxRow, boxTop, colorize, decodeInput, dim, ENTER_SCREEN, fit, frame, inverse, LEAVE_SCREEN } from "./term";
import { CHECKS_POLL_MS, createChecksController } from "./checks-run";
import { ChecksMode } from "./checks";
import { COMMAND_KINDS, criteriaOf, filterCommands, filterNote, initialFilter, nextKind, nextThreshold } from "./call-filter";

export { rankedRepos, WINDOWS };

/** What a row is: one workspace, or one repo (its check runs from every workspace). */
export type Grouping = "workspace" | "repo";

export const PERF_REFRESH_MS = 5_000;

/** How often the process view samples while it is on screen: htop's pace, not the server's. */
export const PROCS_REFRESH_MS = 2_000;

/** Workspaces with the most time first; those with no recorded time go last. */
export function ranked(list: readonly WorkspaceSummary[]): WorkspaceSummary[] {
  const total = ({ summary: s }: WorkspaceSummary) => s.turnMs + s.idleMs + checkTotals(s).ms;

  return [...list].sort((a, b) => total(b) - total(a) || a.ws.localeCompare(b.ws));
}

/** Where the selected workspace's waiting went: blocked on the user (and why), idle, away, and its calls per turn. */
export function waitsLine(s: Summary): string {
  const blocked = `blocked ${duration(s.blockedMs)} (permission ${duration(s.permissionMs)} ${s.permissions}×, questions ${duration(s.questionMs)} ${s.questions}×)`;
  const away = s.awayMs > 0 ? `  away ${duration(s.awayMs)} (over 30m, not idle)` : "";

  return `waits   ${blocked}  idle ${duration(s.idleMs)}${away}  ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} calls/turn`;
}

/** The selected workspace's tokens: input, output, cache, hit rate and context. */
export function tokensLine(s: Summary): string {
  const t = s.tokens;
  const hit = cacheHitRate(t);

  return `tokens  in ${formatTokens(t.input)} out ${formatTokens(t.output)} cache w ${formatTokens(t.cacheCreate)} r ${formatTokens(t.cacheRead)}  hit ${hit === undefined ? "n/a" : `${(hit * 100).toFixed(1)}%`}  context ${formatTokens(t.turns ? t.contextSum / t.turns : 0)} mean, ${formatTokens(t.peakContext)} peak`;
}

/** The selected workspace's cost, compactions and subagents on one line. */
export function extraLine(s: Summary): string {
  const parts: string[] = [];

  if (s.cost.priced + s.cost.unpriced > 0) parts.push(`cost ${costLabel(s.cost)}`);

  if (s.compaction.count) parts.push(`${s.compaction.count} compaction${s.compaction.count === 1 ? "" : "s"} (${s.compaction.auto} auto)`);

  if (s.subagents.count) parts.push(`${s.subagents.count} subagent run${s.subagents.count === 1 ? "" : "s"} ${duration(s.subagents.ms)}, cost ${costLabel(s.subagents.cost)}`);

  return parts.length ? `more    ${parts.join("   ")}` : "";
}

/** `34.2%` cells for the Claude split, so the columns line up. */
const split = (part: number, whole: number) => pct(part, whole).padStart(6);

/** The selected workspace's stages in one row, longest first: `stages CI fixes 2h10m ×2 · implement 1h05m`. */
export function stagesSummaryLine(stages: readonly StageTally[]): string {
  const parts = stages
    .filter((s) => s.wallMs > 0)
    .toSorted((a, b) => b.wallMs - a.wallMs)
    .map((s) => `${stageLabel(s.stage)} ${duration(s.wallMs)}${s.entries > 1 ? ` ×${s.entries}` : ""}`);

  return parts.length ? `stages  ${parts.join(" · ")}` : "";
}

/**
 * The tab as screen rows: a table with one row per workspace (Claude time split into model, tools, time blocked on the user
 * and idle; check runs), the selected workspace's slowest tools and checks, and a legend. Pure.
 */

export function renderPerf(list: readonly WorkspaceSummary[], selected: number, offset: number, height: number, width: number, windowLabel: string, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - SESSIONS_CHROME);
  const header = `${"workspace".padEnd(22)} ${"turns".padStart(5)} ${"in turns".padStart(8)}  ${"model".padStart(6)} ${"tools".padStart(6)} ${"block".padStart(6)} ${"idle".padStart(6)}  ${"checks".padStart(6)} ${"check time".padStart(10)}`;
  const rows: string[] = [boxTop(`Stats · ${windowLabel}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, { ws, summary: s }] of visible.entries()) {
    const active = activeMs(s);
    const checks = checkTotals(s);
    const line = `${ws.slice(0, 22).padEnd(22)} ${String(s.turns).padStart(5)} ${duration(s.turnMs).padStart(8)}  ${split(s.modelMs, active)} ${split(s.toolMs, active)} ${split(s.blockedMs, active)} ${split(s.idleMs, active)}  ${String(checks.count).padStart(6)} ${duration(checks.ms).padStart(10)}`;
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no history yet: it fills as Claude and checks run", inner)) : fit("", inner)));
  const chosen = list[selected]?.summary;
  const tools = chosen ? Object.entries(chosen.tools).sort(([, a], [, b]) => b.ms - a.ms).slice(0, 4) : [];
  const checkMs = chosen ? checkTotals(chosen).ms : 0;
  const byGroup = chosen ? topGroups(chosen.groups) : [];
  rows.push(boxRow(fit(tools.length ? `tools   ${tools.map(([t, v]) => `${t} ${v.count}× ${duration(v.ms)}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(byGroup.length ? `checks  ${byGroup.map(([c, v]) => `${c} ${v.count}× ${duration(v.ms)} ${pct(v.ms, checkMs)}${v.failed ? colorize(` (${v.failed} failed)`, "red") : ""}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(chosen ? waitsLine(chosen) : "", inner)));
  rows.push(boxRow(fit(chosen?.tokens.calls ? tokensLine(chosen) : "", inner)));
  rows.push(boxRow(fit(chosen ? extraLine(chosen) : "", inner)));
  rows.push(boxRow(fit(stagesSummaryLine(list[selected]?.stages ?? []), inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfSessions, { [Action.Refresh]: "reload" })}   w window   b by repo`, inner))));
  rows.push(boxBottom(width, `${list.length} workspace${list.length === 1 ? "" : "s"}`));

  return rows;
}

/**
 * The repo view as screen rows: one row per repo with its check runs (count, run time, queue wait, failures), and for
 * the selected repo each group's exact share of its check time, then the full command of each of its slowest groups. Pure.
 */
export function renderRepos(list: readonly RepoSummary[], selected: number, offset: number, height: number, width: number, windowLabel: string, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - VIEW_CHROME);
  const header = `${"repo".padEnd(22)} ${"runs".padStart(5)} ${"run time".padStart(9)} ${"queued".padStart(9)} ${"failed".padStart(6)}  slowest group`;
  const rows: string[] = [boxTop(`Stats by repo · ${windowLabel}`, width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const [name, g] = topGroups(r.groups)[0] ?? ["", undefined];
    const line = `${r.repo.slice(0, 22).padEnd(22)} ${String(r.count).padStart(5)} ${duration(r.ms).padStart(9)} ${duration(r.queuedMs).padStart(9)} ${String(r.failed).padStart(6)}  ${name} ${g ? pct(g.ms, r.ms) : ""}`;
    const text = fit(line, inner);
    rows.push(boxRow(offset + i === selected ? inverse(text) : text));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit("no check runs yet: they fill as `overbridge check` runs", inner)) : fit("", inner)));
  const chosen = list[selected];
  const groups = chosen ? topGroups(chosen.groups) : [];
  const total = chosen?.ms ?? 0;
  rows.push(boxRow(fit(groups.length ? `groups  ${groups.slice(0, 5).map(([n, g]) => `${n} ${g.count}× ${duration(g.ms)} ${pct(g.ms, total)}${g.failed ? colorize(` (${g.failed} failed)`, "red") : ""}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(groups.length ? `command ${groups.slice(0, 3).map(([n, g]) => `${n}: ${g.fulls[0] ?? n}`).join("   ")}` : "", inner)));
  rows.push(boxRow(fit(groups.length ? `queued  ${groups.slice(0, 5).map(([n, g]) => `${n} ${duration(g.queuedMs)}`).join("   ")}` : "", inner)));
  rows.push(boxRow(message ? bold(fit(message, inner)) : dim(fit(`${legendOf(Keyset.perfSessions, { [Action.Refresh]: "reload" })}   w window   b by workspace`, inner))));
  rows.push(boxBottom(width, `${list.length} repo${list.length === 1 ? "" : "s"}`));

  return rows;
}

/** The rows on screen, tagged with what they are, so the renderer needs no cast. */
export type PerfList =
  | { kind: "repo"; rows: readonly RepoSummary[] }
  | { kind: "workspace"; rows: readonly WorkspaceSummary[] }
  | { kind: "commands"; rows: readonly CommandRow[] }
  | { kind: "denials"; rows: readonly DenialRow[] }
  | { kind: "reviewers"; rows: readonly ReviewerMetrics[] }
  | { kind: "review runs"; rows: readonly WsReview[] }
  | { kind: "procs"; rows: readonly ProcRow[] }
  | { kind: "dashboard"; rows: readonly never[] }
  | { kind: "checks"; rows: readonly never[] };

const CHECKS_MODES: Partial<Record<View, ChecksMode>> = {
  checks: ChecksMode.Queue,
  "check runs": ChecksMode.Recent,
  "bash calls": ChecksMode.BashCalls,
  "repl calls": ChecksMode.ReplCalls,
  "tool calls": ChecksMode.ToolCalls,
};

/** The check queue's mode for a perf view, or undefined for a view of the history. */
export const checksModeOf = (view: View): ChecksMode | undefined => CHECKS_MODES[view];

/** `overbridge perf`: the @perf tab's pane (shown as Stats). */
export async function perfPane() {
  let windowAt = 1;
  /** Until `w` is pressed in a check or call view, each of them keeps its own window (an hour for calls, a day for check runs). */
  let windowPicked = false;
  let selected = 0;
  let offset = 0;
  let scroll = 0;
  let grouping: Grouping = "workspace";
  let view: View = "dashboard";
  let source: CommandSource = "all";
  let sort: CommandSort = "time";
  let commandFilter = initialFilter();
  let denialSort: DenialSort = "count";
  let reviewMode: "reviewers" | "runs" = "reviewers";
  let reviewSort: ReviewSort = "useful/min";
  let reviewRepo: string | undefined;
  let reviewWs: string | undefined;
  let views: PerfViews = loadPerf();
  let usage: UsageSnapshot | undefined = freshUsage(readUsage());
  let procSort: ProcSort = ProcSort.Cpu;
  let tree = false;
  let expanded = new Set<string>();
  const checks = createChecksController();

  const window = () => views.windows[WINDOWS[windowAt]!.label] ?? { workspaces: [], repos: [], dashboard: emptySummary(), commands: [], prs: [], cycles: [], pressure: emptyPressure(), stages: [], reclaims: [], denials: [], reviews: [] };

  const reviewFilter = () => filterOf(reviewRepo, reviewWs);

  const rows = (): PerfList => {
    if (view === "dashboard") return { kind: "dashboard", rows: [] };

    if (checksModeOf(view) !== undefined) return { kind: "checks", rows: [] };

    if (view === "procs") return { kind: "procs", rows: procRows(usage, { tree, expanded, sort: procSort }) };

    if (view === "denials") return { kind: "denials", rows: sortDenials(window().denials, denialSort) };

    if (view === "mob review") return reviewMode === "runs" ? { kind: "review runs", rows: runList(window().reviews, reviewFilter()) } : { kind: "reviewers", rows: reviewerList(window().reviews, reviewFilter(), reviewSort) };

    if (view === "commands") return { kind: "commands", rows: filterCommands(listCommands(window().commands, source, sort), criteriaOf(commandFilter)) };

    return grouping === "repo" ? { kind: grouping, rows: rankedRepos(window().repos) } : { kind: grouping, rows: ranked(window().workspaces) };
  };

  let list = rows();

  let reloadedAtMs = Date.now();
  let reloading = false;
  let forceNext = false;
  let notice = "";
  const painter = createPainter((text) => process.stdout.write(text));

  /** Rebuild the list and keep the cursor on the same row (a group or process), or the nearest one left. */
  const keepSelection = () => {
    const key = list.kind === "procs" ? list.rows[selected]?.key : undefined;
    list = rows();

    if (list.kind === "procs" && key !== undefined) {
      const at = list.rows.findIndex((r) => r.key === key);
      selected = at >= 0 ? at : Math.min(selected, Math.max(0, list.rows.length - 1));
    }
  };

  /** Back to the top of a rebuilt list. */
  const reset = () => {
    selected = offset = scroll = 0;
    list = rows();
  };

  const draw = () => {
    const height = process.stdout.rows ?? 24;
    const width = process.stdout.columns ?? 80;
    selected = Math.min(selected, Math.max(0, list.rows.length - 1));
    const label = WINDOWS[windowAt]!.label;

    if (list.kind === "checks") {
      painter.paint(frame(checks.lines(height, width), height, width));

      return;
    }

    if (list.kind === "dashboard") {
      const w = window();
      const lines = dashboardLines(w.dashboard, w.workspaces.length, w.commands, { prs: w.prs, cycles: w.cycles, pressure: w.pressure, idle: views.idle, idleDays: views.idleDays, stages: w.stages, reclaims: w.reclaims, denials: w.denials });
      scroll = Math.max(0, Math.min(scroll, dashboardMaxOffset(lines.length, height)));
      painter.paint(frame(renderDashboard(lines, scroll, height, width, label, notice), height, width));

      return;
    }

    const body = Math.max(1, height - (list.kind === "workspace" ? SESSIONS_CHROME : VIEW_CHROME));

    if (selected < offset) offset = selected;

    if (selected >= offset + body) offset = selected - body + 1;

    if (list.kind === "procs") {
      painter.paint(frame(renderProcs(list.rows, selected, offset, height, width, { snapshot: usage, sort: procSort, tree, message: notice, now: Date.now() }), height, width));

      return;
    }

    if (list.kind === "reviewers" || list.kind === "review runs") {
      painter.paint(frame(renderMobReview(list, selected, offset, height, width, label, stateOf(reviewMode, reviewSort, reviewRepo, reviewWs), notice), height, width));

      return;
    }

    if (list.kind === "denials") {
      painter.paint(frame(renderDenials(list.rows, selected, offset, height, width, label, denialSort, notice), height, width));

      return;
    }

    const screen = list.kind === "commands" ? renderCommands(list.rows, selected, offset, height, width, label, source, sort, notice, { note: filterNote(commandFilter), total: listCommands(window().commands, source, sort).length }) : list.kind === "repo" ? renderRepos(list.rows, selected, offset, height, width, label, notice) : renderPerf(list.rows, selected, offset, height, width, label, notice);
    painter.paint(frame(screen, height, width));
  };

  /** Ask the server for fresh views (`force`: a rebuild that starts now, for the user's `r`), else compute them here. */
  const reload = async (force: boolean): Promise<void> => {
    if (reloading) {
      // a forced rebuild asked for during another reload runs when that one ends
      forceNext ||= force;

      return;
    }

    reloading = true;
    reloadedAtMs = Date.now();

    try {
      const built = await serverRefreshPerf(force ? { force } : {});
      views = (built ? readPerfCache() : undefined) ?? computePerf();
      list = rows();
      notice = "";
    } catch (e) {
      // keep the last views on screen
      notice = `reload failed: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      reloading = false;
    }

    draw();

    if (forceNext) {
      forceNext = false;
      await reload(true);
    }
  };

  const quit = () => {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
    process.exit(0);
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (data: string) => {
    for (const input of decodeInput(data)) {
      if (input.kind !== "key") continue;

      const keyset = view === "dashboard" ? Keyset.perfDashboard : view === "commands" ? Keyset.perfCommands : view === "denials" ? Keyset.perfDenials : view === "mob review" ? Keyset.perfReviews : view === "procs" ? Keyset.perfProcs : Keyset.perfSessions;
      const action = resolve(keyset, input.key);

      if (action === Action.Quit) quit();
      else if (action === Action.View) {
        view = nextView(view);
        const mode = checksModeOf(view);

        if (mode !== undefined) {
          if (windowPicked) checks.setWindow(WINDOWS[windowAt]!.label, WINDOWS[windowAt]!.ms);
          checks.show(mode);
        }

        reset();
      } else if (input.key === "w" && checksModeOf(view) !== undefined && checksModeOf(view) !== ChecksMode.Queue) {
        windowAt = (windowAt + 1) % WINDOWS.length;
        windowPicked = true;
        checks.setWindow(WINDOWS[windowAt]!.label, WINDOWS[windowAt]!.ms);
        list = rows();
      } else if (checksModeOf(view) !== undefined) checks.key(input.key);
      else if (view === "dashboard" && (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom)) {
        // Bottom overshoots on purpose: the draw clamps the scroll to the last line
        scroll = action === Action.Down ? scroll + 1 : action === Action.Up ? scroll - 1 : action === Action.Top ? 0 : Number.MAX_SAFE_INTEGER;
      } else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, list.rows.length);
      else if (action === Action.Source && view === "commands") {
        source = nextOf(COMMAND_SOURCES, source);
        reset();
      } else if (view === "commands" && (action === Action.Filter || input.key === "t")) {
        const next = action === Action.Filter ? nextKind(commandFilter, COMMAND_KINDS) : nextThreshold(commandFilter);

        notice = next === commandFilter ? "t sets the threshold of the slow filter" : "";
        commandFilter = next;
        reset();
      } else if (action === Action.Sort && view === "commands") {
        sort = nextOf(COMMAND_SORTS, sort);
        reset();
      } else if (action === Action.Sort && view === "denials") {
        denialSort = nextOf(DENIAL_SORTS, denialSort);
        reset();
      } else if (view === "mob review" && (action === Action.Sort || action === Action.Source || action === Action.Enter || input.key === "b")) {
        const choices = filterChoices(window().reviews);

        if (action === Action.Sort) reviewSort = nextOf(REVIEW_SORTS, reviewSort);
        else if (action === Action.Source) reviewRepo = nextFilter(choices.repos, reviewRepo);
        else if (action === Action.Enter) reviewMode = reviewMode === "reviewers" ? "runs" : "reviewers";
        else reviewWs = nextFilter(choices.workspaces, reviewWs);
        reset();
      } else if (action === Action.Sort && view === "procs") {
        procSort = nextOf(PROC_SORTS, procSort);
        reset();
      } else if (action === Action.Expand && list.kind === "procs") {
        const group = list.rows[selected]?.group;

        if (group !== undefined) {
          expanded = new Set(expanded.has(group) ? [...expanded].filter((g) => g !== group) : [...expanded, group]);
          keepSelection();
        }
      } else if (input.key === "t" && view === "procs") {
        tree = !tree;
        expanded = new Set();
        keepSelection();
      } else if (input.key === "b" && view === "sessions") {
        grouping = grouping === "repo" ? "workspace" : "repo";
        reset();
      } else if (input.key === "w") {
        // every window is in the views already
        windowAt = (windowAt + 1) % WINDOWS.length;
        list = rows();
      } else if (action === Action.Refresh && view === "procs") {
        usage = sampleUsage(usage) ?? usage;
        keepSelection();
      } else if (action === Action.Refresh) void reload(true);
    }

    draw();
  });
  process.stdout.on("resize", () => {
    painter.invalidate();
    draw();
  });

  // a hidden tab reloads only now and then (shouldPoll), and an unchanged frame is not written
  // a `perf` event means the server wrote perf.json: read it at once (no new rebuild), and a hidden tab stops polling
  const showCached = () => {
    const cached = readPerfCache();

    if (!cached) return;
    views = cached;
    list = rows();
    draw();
  };

  const events = subscribeEvents({
    onChange: (key) => {
      if (key === "perf") showCached();
    },
    onConnection: (up) => {
      if (up) showCached();
    },
  });

  setInterval(() => {
    if (shouldPoll(PERF_TAB, readView(), reloadedAtMs, Date.now(), events.live())) void reload(false);
  }, PERF_REFRESH_MS);

  // the check queue moves by the second, so its views re-read it on their own tick
  setInterval(() => {
    if (checksModeOf(view) === undefined || readView().focused !== PERF_TAB) return;
    checks.tick();
    draw();
  }, CHECKS_POLL_MS);

  // the process view samples itself while it is on screen and focused, and reads the server's sample otherwise
  setInterval(() => {
    if (view !== "procs") return;
    usage = readView().focused === PERF_TAB ? (sampleUsage(usage) ?? usage) : (freshUsage(readUsage()) ?? usage);
    keepSelection();
    draw();
  }, PROCS_REFRESH_MS);
  draw();
  await new Promise(() => {});
}
