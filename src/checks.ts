import { Outcome, outcomeOf, type QueueView, type Ticket, ticketKey, ticketName } from "./check-queue";
import { type Move, movedIndex, type QueueOverrides, spreadKeys } from "./check-priority";
import { type EstimateStore, type Eta, etaSlots, formatDuration, lastDoneMs, queueEtas } from "./check-estimate";
import { addedText, contextByCheck } from "./context-stats";
import type { ContextCall } from "./context-track";
import type { CheckRecord, HistoryStore } from "./history";
import { type BadgeIcon, badgeFromIcons, type TabBadge } from "./tab-badge";
import { Action, Keyset, legendOf } from "./keys";
import { bold, boxBottom, type Color, boxRow, boxTop, cell, colorize, dim, fit, inverse, stripControl, textWidth } from "./term";
import { ICON } from "./icons";
import { type Column, ColumnKind, markCell, type SortState, sortTitle } from "./table-sort";

/** One check as the check queue view lists it. */
export interface CheckRow {
  ticket: Ticket;
  /** Sort key under the current overrides. */
  key: number;
  running: boolean;
  /** Where the check is in queue order: running first, then the waiting in the order they start. */
  order: number;
}

/** Running checks first, then the waiting ones in the order they will start; `queue` is already in queue order. */
export const checkRows = (queue: QueueView, overrides: QueueOverrides): CheckRow[] =>
  [...queue.running.map((ticket) => ({ ticket, key: ticketKey(ticket, overrides), running: true })), ...queue.waiting.map((ticket) => ({ ticket, key: ticketKey(ticket, overrides), running: false }))].map((r, order) => ({ ...r, order }));

/** Milliseconds until a running check is done or a waiting one starts; undefined when it cannot be known. */
const etaMs = (r: CheckRow, eta: Eta | undefined) => (r.running ? eta?.doneMs : eta?.startMs);

/** The queue view's columns. `state` sorts by how long the check has been running or waiting; `est` and `eta` come from the estimates. */
export const queueColumns = (estimates: QueueEstimates = NO_ESTIMATES): readonly Column<CheckRow>[] => [
  { id: "queue", label: "#", kind: ColumnKind.Count, startsAsc: true, value: (r) => r.order },
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (r) => r.ticket.ws },
  { id: "repo", label: "repo", kind: ColumnKind.String, value: (r) => r.ticket.repo },
  { id: "state", label: "state", kind: ColumnKind.Duration, value: (r) => -(r.running ? (r.ticket.runningSinceMs ?? r.ticket.queuedAtMs) : r.ticket.queuedAtMs) },
  { id: "est", label: "est", kind: ColumnKind.Duration, value: (r) => estimates.etas.get(ticketName(r.ticket))?.runMs },
  { id: "eta", label: "eta", kind: ColumnKind.Duration, startsAsc: true, value: (r) => etaMs(r, estimates.etas.get(ticketName(r.ticket))) },
  { id: "command", label: "command", kind: ColumnKind.String, value: (r) => r.ticket.command },
];

/** True when `sort` leaves the queue in the order it will run, so a check can be moved. */
export const isQueueOrder = (sort: SortState | undefined): boolean => !sort || (sort.column === "queue" && !sort.desc);

/**
 * The overrides after moving `rows[selected]`: the waiting checks take the same keys in their new order, so a move
 * never needs a key between two others. Undefined when the check is running or already there.
 */
export function movedOverrides(rows: readonly CheckRow[], selected: number, move: Move, overrides: QueueOverrides): QueueOverrides | undefined {
  const chosen = rows[selected];

  if (!chosen || chosen.running) {
    return undefined;
  }

  const waiting = rows.filter((r) => !r.running);
  const from = waiting.indexOf(chosen);
  const to = movedIndex(waiting.length, from, move);

  if (to === undefined) {
    return undefined;
  }

  const reordered = waiting.toSpliced(from, 1).toSpliced(to, 0, chosen);
  const keys = spreadKeys(waiting.map((r) => r.key));
  const live = new Set(rows.map((r) => ticketName(r.ticket)));
  const kept = Object.entries(overrides).filter(([name]) => live.has(name));

  return { ...Object.fromEntries(kept), ...Object.fromEntries(reordered.map((r, i) => [ticketName(r.ticket), keys[i] ?? r.key])) };
}

/** What the check views of the @perf tab show: the live queue, the runs that finished recently, or the recent Bash, REPL or all tool calls. */
export const ChecksMode = { Queue: "queue", Recent: "recent", BashCalls: "bash", ReplCalls: "repl", ToolCalls: "tools" } as const;

export type ChecksMode = (typeof ChecksMode)[keyof typeof ChecksMode];


const EMPTY = "no checks queued; `overbridge check <repo> -- <cmd>` queues one";
const LEGEND = `${legendOf(Keyset.checksQueue, { [Action.Down]: "select", [Action.Delete]: "kill" })}   K/J T/B reorder`;
const RECENT_EMPTY = "no checks finished in this window";
const RECENT_LEGEND = `${legendOf(Keyset.checksRecent, { [Action.Down]: "select" })}   t threshold   w window`;

/** Rows the frame takes beyond the list: top border, header, footer, bottom border. */
export const CHECKS_CHROME = 4;

const ICON_COLUMNS = 2;
const WS_COLUMNS = 24;
const REPO_COLUMNS = 14;
const STATE_COLUMNS = 9;

export { formatDuration };

export interface ChecksView {
  /** The window's label for the title, "24h" when absent. */
  windowLabel?: string;
  /** The active filter's words ("slow > 1m"); empty or absent for none. */
  filterNote?: string;
  /** Runs read before the filter, to show "shown of total". */
  total?: number;
  selected: number;
  offset: number;
  height: number;
  width: number;
  message: string;
  now: number;
  /** The sort in force, for the header marker; none shows the default order. */
  sort?: SortState;
}

/** The queue view's estimates: each ticket's ETA by `ticketName`, and when the queue should be empty. */
export interface QueueEstimates {
  etas: ReadonlyMap<string, Eta>;
  clearMs?: number;
}

const NO_ESTIMATES: QueueEstimates = { etas: new Map() };

/** Estimates for a live queue from past run times; `maxParallel` caps the lanes when known. */
export function queueEstimates(queue: QueueView, store: EstimateStore, now: number, maxParallel?: number): QueueEstimates {
  const etas = queueEtas(queue, store, etaSlots(queue.running.length, maxParallel), now, ticketName);

  return { etas, clearMs: lastDoneMs([...etas.values()].map((eta) => eta.doneMs)) };
}

const EST_COLUMNS = 7;
const ETA_COLUMNS = 13;

/** `~3m05s`, or `?` when the exact command has never finished in its repo. */
const estText = (eta: Eta | undefined) => (eta?.runMs === undefined ? "?" : `~${formatDuration(eta.runMs)}`);

/** A running check's time left, or a waiting one's start; blank when it cannot be known. */
const etaText = (r: CheckRow, eta: Eta | undefined) => {
  if (r.running) {
    if (eta?.doneMs === undefined) {
      return "";
    }

    return eta.doneMs > 0 ? `done ~${formatDuration(eta.doneMs)}` : "overdue";
  }

  return eta?.startMs === undefined ? "" : `start ~${formatDuration(eta.startMs)}`;
};

const iconCell = (icon: string | undefined) => {
  const clean = stripControl(icon ?? "");

  return textWidth(clean) <= ICON_COLUMNS ? cell(clean, ICON_COLUMNS) : fit(clean, ICON_COLUMNS);
};

const rowText = (r: CheckRow, now: number, estimates: QueueEstimates) => {
  const t = r.ticket;
  const state = r.running ? `▶ ${formatDuration(now - (t.runningSinceMs ?? now))}` : `⧗ ${formatDuration(now - t.queuedAtMs)}`;
  const eta = estimates.etas.get(ticketName(t));

  return `${iconCell(t.icon)} ${cell(t.ws.slice(0, WS_COLUMNS), WS_COLUMNS)} ${cell(t.repo.slice(0, REPO_COLUMNS), REPO_COLUMNS)} ${cell(state, STATE_COLUMNS)} ${cell(estText(eta), EST_COLUMNS)} ${cell(etaText(r, eta), ETA_COLUMNS)} ${stripControl(t.command)}`;
};

/** The bottom border's estimate: when the queue as a whole should be empty. */
const queueDoneText = ({ clearMs }: QueueEstimates) => (clearMs !== undefined && clearMs > 0 ? ` · clear ~${formatDuration(clearMs)}` : "");

/** The check queue view as screen rows. Pure, so it is snapshot-tested. */
export function renderChecks(rows: readonly CheckRow[], { selected, offset, height, width, message, now, sort }: ChecksView, estimates: QueueEstimates = NO_ESTIMATES): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CHECKS_CHROME);
  const m = (label: string, width: number, id: string) => markCell(cell(label, width), label, sort, id);
  const head = `${m("#", ICON_COLUMNS, "queue")} ${m("workspace", WS_COLUMNS, "workspace")} ${m("repo", REPO_COLUMNS, "repo")} ${m("state", STATE_COLUMNS, "state")} ${m("est", EST_COLUMNS, "est")} ${m("eta", ETA_COLUMNS, "eta")} ${markCell("command", "command", sort, "command", true)}`;
  const visible = rows.slice(offset, offset + body);

  const lines = visible.map((r, i) => {
    const text = fit(rowText(r, now, estimates), inner);

    return boxRow(offset + i === selected ? inverse(text) : r.running ? colorize(text, "blue") : text);
  });

  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(EMPTY, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(LEGEND, inner));
  const running = rows.filter((r) => r.running).length;

  return [boxTop(`Check queue${sort ? ` · ${sortTitle(sort, queueColumns())}` : ""}`, width), boxRow(dim(fit(head, inner))), ...lines, ...padding, boxRow(footer), boxBottom(width, `${running} running · ${rows.length - running} waiting${queueDoneText(estimates)}`, "blue")];
}

/** Identifies a finished run across re-reads, so the cursor can stay on it. */
export const recentKey = (r: RecentCheck) => `${r.ws}@${r.record.at}`;

/** One finished check run, with the workspace whose history holds it. */
export interface RecentCheck {
  ws: string;
  record: CheckRecord;
  /** Where the Bash call that ran it sat in the context, when its turn's transcript was read. */
  ctx?: ContextCall;
}

/** How long the recent view looks back. */
export const RECENT_WINDOW_MS = 24 * 60 * 60_000;

/** At most this many runs, newest first. */
export const RECENT_LIMIT = 500;

/** Every check run in `store` that ended at or after `sinceMs`, newest first, at most `limit`. */
export const recentChecks = (store: HistoryStore, sinceMs: number, limit = RECENT_LIMIT): RecentCheck[] =>
  store
    .workspaces()
    .flatMap((ws) => {
      const records = store.read(ws, sinceMs);
      const contexts = contextByCheck(ws, records);

      return records.flatMap((record): RecentCheck[] => {
        if (record.kind !== "check") return [];
        const ctx = contexts.get(record.at);

        return [ctx ? { ws, record, ctx } : { ws, record }];
      });
    })
    .toSorted((a, b) => b.record.at - a.record.at)
    .slice(0, limit);

const OUTCOME_TEXT: Record<Outcome, string> = {
  [Outcome.Passed]: "✓ ok",
  [Outcome.Failed]: "✗ exit",
  [Outcome.TimedOut]: "⏱ timeout",
  [Outcome.Stalled]: "⏸ stalled",
  [Outcome.GaveUp]: "⧗ gave up",
  [Outcome.Killed]: "■ killed",
};

const outcomeText = (record: CheckRecord) => {
  const outcome = outcomeOf(record);

  return outcome === Outcome.Failed ? `${OUTCOME_TEXT[outcome]} ${record.exit}` : OUTCOME_TEXT[outcome];
};

const OUTCOME_COLOR: Record<Outcome, Color> = {
  [Outcome.Passed]: "green",
  [Outcome.Failed]: "red",
  [Outcome.TimedOut]: "red",
  [Outcome.Stalled]: "red",
  [Outcome.GaveUp]: "yellow",
  [Outcome.Killed]: "grey",
};

const AGO_COLUMNS = 10;
const RESULT_COLUMNS = 11;
const TIME_COLUMNS = 7;
const CTX_COLUMNS = 7;

/** The check runs view's columns. `ended` sorts by time, so its first press lists the newest first. */
export const RECENT_COLUMNS: readonly Column<RecentCheck>[] = [
  { id: "ended", label: "ended", kind: ColumnKind.Duration, startsAsc: true, value: (r) => -r.record.at },
  { id: "workspace", label: "workspace", kind: ColumnKind.String, value: (r) => r.ws },
  { id: "repo", label: "repo", kind: ColumnKind.String, value: (r) => r.record.repo },
  { id: "result", label: "result", kind: ColumnKind.String, value: (r) => outcomeText(r.record) },
  { id: "wait", label: "wait", kind: ColumnKind.Duration, value: (r) => r.record.queuedMs },
  { id: "run", label: "run", kind: ColumnKind.Duration, value: (r) => r.record.runMs },
  { id: "context", label: "context", kind: ColumnKind.Number, value: (r) => r.ctx?.added },
  { id: "command", label: "command", kind: ColumnKind.String, value: (r) => r.record.full ?? r.record.command },
];

const recentText = ({ ws, record, ctx }: RecentCheck, now: number) =>
  [
    cell(`${formatDuration(now - record.at)} ago`, AGO_COLUMNS),
    cell(ws.slice(0, WS_COLUMNS), WS_COLUMNS),
    cell(record.repo.slice(0, REPO_COLUMNS), REPO_COLUMNS),
    cell(outcomeText(record), RESULT_COLUMNS),
    cell(formatDuration(record.queuedMs), TIME_COLUMNS),
    cell(record.runMs ? formatDuration(record.runMs) : "-", TIME_COLUMNS),
    cell(addedText(ctx), CTX_COLUMNS),
    stripControl(record.full ?? record.command),
  ].join(" ");

/** Totals for the recent view's bottom border: runs, failures, and the time spent running and waiting. */
export function recentTotals(rows: readonly RecentCheck[]): string {
  const failed = rows.filter((r) => outcomeOf(r.record) !== Outcome.Passed).length;
  const runMs = rows.reduce((sum, r) => sum + r.record.runMs, 0);
  const queuedMs = rows.reduce((sum, r) => sum + r.record.queuedMs, 0);

  return `${rows.length} runs · ${failed} not ok · ran ${formatDuration(runMs)} · waited ${formatDuration(queuedMs)}`;
}

/** The check runs view as screen rows: finished runs, newest first. Pure, so it is snapshot-tested. */
export function renderRecent(rows: readonly RecentCheck[], { selected, offset, height, width, message, now, windowLabel = "24h", filterNote = "", total = rows.length, sort }: ChecksView): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CHECKS_CHROME);
  const m = (label: string, width: number, id: string) => markCell(cell(label, width), label, sort, id);
  const head = [m("ended", AGO_COLUMNS, "ended"), m("workspace", WS_COLUMNS, "workspace"), m("repo", REPO_COLUMNS, "repo"), m("result", RESULT_COLUMNS, "result"), m("wait", TIME_COLUMNS, "wait"), m("run", TIME_COLUMNS, "run"), m("context", CTX_COLUMNS, "context"), markCell("command", "command", sort, "command", true)].join(" ");
  const visible = rows.slice(offset, offset + body);

  const lines = visible.map((r, i) => {
    const text = fit(recentText(r, now), inner);

    return boxRow(offset + i === selected ? inverse(text) : colorize(text, OUTCOME_COLOR[outcomeOf(r.record)]));
  });

  const padding = Array.from({ length: body - visible.length }, (_, i) => boxRow(rows.length === 0 && i === 0 ? dim(fit(filterNote ? `no check runs match ${filterNote}` : RECENT_EMPTY, inner)) : fit("", inner)));
  const footer = message.startsWith("error: ") ? colorize(fit(message, inner), "red") : message ? bold(fit(message, inner)) : dim(fit(RECENT_LEGEND, inner));

  return [boxTop(`Recent checks (${windowLabel})${filterNote ? ` · ${filterNote} · ${rows.length} of ${total}` : ""}${sort ? ` · ${sortTitle(sort, RECENT_COLUMNS)}` : ""}`, width), boxRow(dim(fit(head, inner))), ...lines, ...padding, boxRow(footer), boxBottom(width, recentTotals(rows), "blue")];
}

export const CHECK_RUNNING_ICON: BadgeIcon = { icon: ICON.Sync, color: "yellow", rank: 0 };

export const CHECK_WAITING_ICON: BadgeIcon = { icon: ICON.Hourglass, color: "grey", rank: 1 };

/** The @perf card's badge: an icon per running check, then one per waiting check; none when the queue is empty. */
export function checksBadge(queue: QueueView): TabBadge | undefined {
  const icons = [...queue.running.map(() => CHECK_RUNNING_ICON), ...queue.waiting.map(() => CHECK_WAITING_ICON)];

  return icons.length ? badgeFromIcons(icons) : undefined;
}
