import { dirname } from "node:path";
import { queueDir, readQueue, stopTicket, ticketName } from "./check-tickets";
import { Move, readOverrides, readOverridesForWrite, writeOverrides } from "./check-priority";
import { CHECKS_CHROME, type CheckRow, checkRows, ChecksMode, isQueueOrder, queueColumns, queueEstimates, type QueueEstimates, movedOverrides, RECENT_COLUMNS, RECENT_WINDOW_MS, type RecentCheck, recentChecks, recentKey, renderChecks, renderRecent } from "./checks";
import { readEstimates, seedEstimates, seedRuns } from "./check-estimate";
import { historyStore } from "./history";
import { CALLS_CHROME, CALLS_WINDOW_MS, type CallsView, callColumns, CallTool, callKey, type RecentCall, recentCalls, renderCalls } from "./recent-calls";
import { CALL_KINDS, CHECK_KINDS, criteriaOf, filterCalls, filterChecks, filterNote, FilterKind, initialFilter, nextKind, nextThreshold } from "./call-filter";
import { RECENT_CALLS_DEFAULT, RECENT_CHECKS_DEFAULT } from "./stats-defaults";
import { type Column, flipDirection, type SortState, sortRows, stepColumn } from "./table-sort";
import { Action, Keyset, moveSelection, resolve } from "./keys";
import { stripControl } from "./term";
import { errorMessage } from "./util";

const POLL_MS = 1_000;

/** Reading every workspace's history is heavier than the queue, so the recent view refreshes less often. */
const RECENT_POLL_MS = 5_000;

/** The calls views: which tool each lists. */
const CALL_MODES = new Map<ChecksMode, CallTool>([
  [ChecksMode.BashCalls, CallTool.Bash],
  [ChecksMode.ReplCalls, CallTool.Repl],
  [ChecksMode.ToolCalls, CallTool.All],
]);

const SEED_WINDOW_MS = 7 * 24 * 60 * 60_000;

const MOVE_KEYS = new Map<string, Move>([
  ["K", Move.Up],
  ["J", Move.Down],
  ["T", Move.Top],
  ["B", Move.Bottom],
]);

/** The check queue as a view another pane hosts (the @perf tab): it draws into the rows it is given and takes the keys that pane does not. */
export interface ChecksController {
  /** Show the live queue or the recent runs, from the top of the list. */
  show(mode: ChecksMode): void;
  /** Look back `ms` (undefined: all history) in the check runs and call views, called `label`; until set each view keeps its own window. */
  setWindow(label: string, ms: number | undefined): void;
  /** The view as `height` rows of `width` columns. */
  lines(height: number, width: number): string[];
  /** Act on `key`; quitting and switching views stay with the host. */
  key(key: string): void;
  /** Re-read on the host's tick: the queue every call, the recent runs at most every `RECENT_POLL_MS`. */
  tick(): void;
}

/** How often the host should call `tick` while the view is on screen. */
export const CHECKS_POLL_MS = POLL_MS;

const NAV_ACTIONS = new Set<Action>([Action.Down, Action.Up, Action.Top, Action.Bottom]);
const SORT_ACTIONS = new Set<Action>([Action.SortNext, Action.SortPrev, Action.SortDir]);

const describe = (r: CheckRow) => stripControl(`${r.ticket.ws}/${r.ticket.repo}: ${r.ticket.command}`);

class ChecksView implements ChecksController {
  private readonly dir = queueDir();
  /** `fault` is why order.state is ignored, shown until the file reads again. */
  private fault = "";
  private estimates: QueueEstimates = { etas: new Map() };
  private rows: CheckRow[] = [];
  /** What was read, and what the filter leaves of it. */
  private rawRecent: RecentCheck[] = [];
  private rawCalls: RecentCall[] = [];
  private recent: RecentCheck[] = [];
  private calls: RecentCall[] = [];
  private filter = initialFilter();
  private window: { label: string; ms: number | undefined } | undefined;
  private recentReadMs = 0;
  private mode: ChecksMode = ChecksMode.Queue;

  /** The sort of each view while the pane lives; the queue keeps queue order, the rest start slowest first (`stats-defaults.ts`). */
  private readonly sorts = new Map<ChecksMode, SortState | undefined>([
    [ChecksMode.Recent, RECENT_CHECKS_DEFAULT],
    [ChecksMode.BashCalls, RECENT_CALLS_DEFAULT],
    [ChecksMode.ReplCalls, RECENT_CALLS_DEFAULT],
    [ChecksMode.ToolCalls, RECENT_CALLS_DEFAULT],
  ]);

  /** The ticket `d` asked to kill, until `y` confirms or another key cancels. */
  private killing: string | undefined;
  private selected = 0;
  private offset = 0;
  private message = "";

  constructor() {
    // a store from before this build: build it from the last week of history once, when the host pane starts
    seedEstimates(dirname(this.dir), seedRuns(recentChecks(historyStore(), Date.now() - SEED_WINDOW_MS, Number.POSITIVE_INFINITY)));
  }

  private read(): CheckRow[] {
    const overrides = this.readOverrides();
    const queue = readQueue(this.dir, overrides);
    this.estimates = queueEstimates(queue, readEstimates(dirname(this.dir)), Date.now());

    return checkRows(queue, overrides);
  }

  private readOverrides() {
    try {
      const good = readOverridesForWrite(this.dir);
      this.fault = "";

      return good;
    } catch (e) {
      this.fault = `error: moves are ignored: ${errorMessage(e)}`;

      return readOverrides(this.dir);
    }
  }

  private callTool = () => CALL_MODES.get(this.mode) ?? CallTool.Bash;
  private isCalls = () => CALL_MODES.has(this.mode);
  private kinds = () => (this.isCalls() ? CALL_KINDS : CHECK_KINDS);
  private windowLabel = () => this.window?.label ?? (this.isCalls() ? "1h" : "24h");

  private sinceMs(): number {
    if (this.window) return this.window.ms === undefined ? 0 : Date.now() - this.window.ms;

    return Date.now() - (this.isCalls() ? CALLS_WINDOW_MS : RECENT_WINDOW_MS);
  }

  /** The filter first, then the sort, so a sorted view still shows only what the filter keeps. */
  private apply(): void {
    const sort = this.sorts.get(this.mode);
    this.calls = sortRows(filterCalls(this.rawCalls, criteriaOf(this.filter)), callColumns(this.callTool() === CallTool.All), sort);
    this.recent = sortRows(filterChecks(this.rawRecent, criteriaOf(this.filter)), RECENT_COLUMNS, sort);
  }

  /** The columns of the view on screen. */
  private columns(): readonly Column<never>[] {
    if (this.mode === ChecksMode.Queue) return queueColumns(this.estimates);

    return this.isCalls() ? callColumns(this.callTool() === CallTool.All) : RECENT_COLUMNS;
  }

  private listLength(): number {
    if (this.mode === ChecksMode.Queue) return this.rows.length;

    return this.isCalls() ? this.calls.length : this.recent.length;
  }

  /** Re-read the list on screen; the cursor stays on the same check while it is listed. */
  private reload(): void {
    if (this.isCalls()) {
      const shown = this.calls[this.selected];
      this.rawCalls = recentCalls(historyStore(), this.callTool(), this.sinceMs(), Date.now());
      this.apply();
      this.recentReadMs = Date.now();
      this.keepCursor(shown ? this.calls.findIndex((c) => callKey(c) === callKey(shown)) : -1);

      return;
    }

    if (this.mode === ChecksMode.Recent) {
      const shown = this.recent[this.selected];
      this.rawRecent = recentChecks(historyStore(), this.sinceMs());
      this.apply();
      this.recentReadMs = Date.now();
      this.keepCursor(shown ? this.recent.findIndex((r) => recentKey(r) === recentKey(shown)) : -1);

      return;
    }

    const current = this.rows[this.selected];
    const name = current && ticketName(current.ticket);
    this.rows = sortRows(this.read(), queueColumns(this.estimates), this.sorts.get(this.mode));
    this.keepCursor(this.rows.findIndex((r) => ticketName(r.ticket) === name));
  }

  private keepCursor(at: number): void {
    if (at >= 0) this.selected = at;
  }

  private moveSelected(move: Move): void {
    const refusal = this.moveRefusal();

    if (refusal) {
      this.message = refusal;

      return;
    }

    try {
      const next = movedOverrides(this.rows, this.selected, move, readOverridesForWrite(this.dir));

      if (next) writeOverrides(this.dir, next);
    } catch (e) {
      this.message = `error: could not save the queue order: ${errorMessage(e)}`;
    }

    this.reload();
  }

  private moveRefusal(): string | undefined {
    if (this.rows[this.selected]?.running) return "a running check has already started; only waiting checks move";

    if (!isQueueOrder(this.sorts.get(this.mode))) return "sort by # (queue order) to move checks";

    if (this.rows.some((r) => r.ticket.rank === undefined)) return "an older overbridge has a check queued, so the queue runs in time order until it leaves";

    return undefined;
  }

  private askKill(): void {
    const chosen = this.rows[this.selected];

    if (!chosen) return;

    this.killing = ticketName(chosen.ticket);
    this.message = `kill ${describe(chosen)}? y to confirm, any other key cancels`;
  }

  private confirmKill(name: string): void {
    const chosen = this.rows.find((r) => ticketName(r.ticket) === name);

    if (!chosen) {
      this.message = "that check already finished";

      return;
    }

    try {
      stopTicket(chosen.ticket, this.dir);
      this.message = `killed ${describe(chosen)}`;
    } catch (e) {
      this.message = `error: could not kill the check: ${errorMessage(e)}`;
    }

    this.reload();
  }

  setWindow(label: string, ms: number | undefined): void {
    this.window = { label, ms };

    if (this.mode !== ChecksMode.Queue) {
      this.selected = this.offset = 0;
      this.reload();
    }
  }

  show(next: ChecksMode): void {
    this.mode = next;
    this.filter = { ...this.filter, kind: FilterKind.All };
    this.selected = 0;
    this.offset = 0;
    this.killing = undefined;
    this.message = "";
    this.reload();
  }

  lines(height: number, width: number): string[] {
    this.selected = Math.min(this.selected, Math.max(0, this.listLength() - 1));
    const body = Math.max(1, height - (this.isCalls() ? CALLS_CHROME : CHECKS_CHROME));

    if (this.selected < this.offset) this.offset = this.selected;

    if (this.selected >= this.offset + body) this.offset = this.selected - body + 1;

    const total = this.isCalls() ? this.rawCalls.length : this.rawRecent.length;

    const view: CallsView = {
      selected: this.selected,
      offset: this.offset,
      height,
      width,
      message: this.message || this.fault,
      now: Date.now(),
      windowLabel: this.windowLabel(),
      filterNote: filterNote(this.filter),
      total,
    };

    const sort = this.sorts.get(this.mode);

    if (sort) view.sort = sort;

    if (this.isCalls()) return renderCalls(this.calls, this.callTool(), view);

    return this.mode === ChecksMode.Queue ? renderChecks(this.rows, view, this.estimates) : renderRecent(this.recent, view);
  }

  /** The filter and threshold keys of the history views; whether `key` was one. */
  private filterKey(action: Action | undefined, key: string): boolean {
    if (this.mode === ChecksMode.Queue || !(action === Action.Filter || key === "t")) return false;
    const next = action === Action.Filter ? nextKind(this.filter, this.kinds()) : nextThreshold(this.filter);

    if (next === this.filter) this.message = "t sets the threshold of the slow and large filters";
    this.filter = next;
    this.selected = this.offset = 0;
    this.apply();

    return true;
  }

  private sortKey(action: Action | undefined): void {
    const current = this.sorts.get(this.mode);
    const cols = this.columns();

    this.sorts.set(this.mode, action === Action.SortNext ? stepColumn(current, cols, 1) : action === Action.SortPrev ? stepColumn(current, cols, -1) : flipDirection(current, cols));
    this.reload();
  }

  key(key: string): void {
    this.message = "";
    const queue = this.mode === ChecksMode.Queue;
    const move = queue ? MOVE_KEYS.get(key) : undefined;
    const pending = this.killing;
    this.killing = undefined;
    const action = resolve(queue ? Keyset.checksQueue : Keyset.checksRecent, key);

    if (this.filterKey(action, key)) return;

    if (pending && key === "y") this.confirmKill(pending);
    else if (action === Action.Delete) this.askKill();
    else if (action !== undefined && NAV_ACTIONS.has(action)) this.selected = moveSelection(action, this.selected, this.listLength());
    else if (action !== undefined && SORT_ACTIONS.has(action)) this.sortKey(action);
    else if (move) this.moveSelected(move);
    else if (action === Action.Refresh) this.reload();
  }

  tick(): void {
    if (this.mode === ChecksMode.Queue || Date.now() - this.recentReadMs >= RECENT_POLL_MS) this.reload();
  }
}

/** The check queue and the runs that finished recently, as a view over `<meta>/check-queue`. Seeds the run-time store at once; reads the queue when first shown. */
export function createChecksController(): ChecksController {
  return new ChecksView();
}
