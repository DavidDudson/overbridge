import { dirname } from "node:path";
import { queueDir, readQueue, stopTicket, ticketName } from "./check-queue";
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

/** The check queue and the runs that finished recently, as a view over `<meta>/check-queue`. Seeds the run-time store at once; reads the queue when first shown. */
export function createChecksController(): ChecksController {
  const dir = queueDir();

  /** `fault` is why order.state is ignored, shown until the file reads again. */
  let fault = "";

  const read = (): CheckRow[] => {
    const overrides = (() => {
      try {
        const good = readOverridesForWrite(dir);
        fault = "";

        return good;
      } catch (e) {
        fault = `error: moves are ignored: ${errorMessage(e)}`;

        return readOverrides(dir);
      }
    })();

    const queue = readQueue(dir, overrides);
    estimates = queueEstimates(queue, readEstimates(dirname(dir)), Date.now());

    return checkRows(queue, overrides);
  };

  const readRecent = (): RecentCheck[] => recentChecks(historyStore(), sinceMs());

  // a store from before this build: build it from the last week of history once, when the host pane starts
  seedEstimates(dirname(dir), seedRuns(recentChecks(historyStore(), Date.now() - SEED_WINDOW_MS, Number.POSITIVE_INFINITY)));

  let estimates: QueueEstimates = { etas: new Map() };
  let rows: CheckRow[] = [];
  /** What was read, and what the filter leaves of it. */
  let rawRecent: RecentCheck[] = [];
  let rawCalls: RecentCall[] = [];
  let recent: RecentCheck[] = [];
  let calls: RecentCall[] = [];
  let filter = initialFilter();
  let window: { label: string; ms: number | undefined } | undefined;
  let recentReadMs = 0;
  let mode: ChecksMode = ChecksMode.Queue;

  /** The sort of each view while the pane lives; the queue keeps queue order, the rest start slowest first (`stats-defaults.ts`). */
  const sorts = new Map<ChecksMode, SortState | undefined>([
    [ChecksMode.Recent, RECENT_CHECKS_DEFAULT],
    [ChecksMode.BashCalls, RECENT_CALLS_DEFAULT],
    [ChecksMode.ReplCalls, RECENT_CALLS_DEFAULT],
    [ChecksMode.ToolCalls, RECENT_CALLS_DEFAULT],
  ]);

  /** The ticket `d` asked to kill, until `y` confirms or another key cancels. */
  let killing: string | undefined;
  let selected = 0;
  let offset = 0;
  let message = "";

  const callTool = () => CALL_MODES.get(mode) ?? CallTool.Bash;
  const isCalls = () => CALL_MODES.has(mode);

  const kinds = () => (isCalls() ? CALL_KINDS : CHECK_KINDS);
  const windowLabel = () => window?.label ?? (isCalls() ? "1h" : "24h");
  const sinceMs = () => (window ? (window.ms === undefined ? 0 : Date.now() - window.ms) : Date.now() - (isCalls() ? CALLS_WINDOW_MS : RECENT_WINDOW_MS));

  /** The filter first, then the sort, so a sorted view still shows only what the filter keeps. */
  const apply = () => {
    calls = sortRows(filterCalls(rawCalls, criteriaOf(filter)), callColumns(callTool() === CallTool.All), sorts.get(mode));
    recent = sortRows(filterChecks(rawRecent, criteriaOf(filter)), RECENT_COLUMNS, sorts.get(mode));
  };

  /** The columns of the view on screen. */
  const columns = (): readonly Column<never>[] => (mode === ChecksMode.Queue ? queueColumns(estimates) : isCalls() ? callColumns(callTool() === CallTool.All) : RECENT_COLUMNS);

  const listLength = () => (mode === ChecksMode.Queue ? rows.length : isCalls() ? calls.length : recent.length);

  /** Re-read the list on screen; the cursor stays on the same check while it is listed. */
  const reload = () => {
    if (isCalls()) {
      const shown = calls[selected];
      rawCalls = recentCalls(historyStore(), callTool(), sinceMs(), Date.now());
      apply();
      recentReadMs = Date.now();
      const at = shown ? calls.findIndex((c) => callKey(c) === callKey(shown)) : -1;

      if (at >= 0) {
        selected = at;
      }

      return;
    }

    if (mode === ChecksMode.Recent) {
      const shown = recent[selected];
      rawRecent = readRecent();
      apply();
      recentReadMs = Date.now();
      const at = shown ? recent.findIndex((r) => recentKey(r) === recentKey(shown)) : -1;

      if (at >= 0) {
        selected = at;
      }

      return;
    }

    const current = rows[selected];
    const name = current && ticketName(current.ticket);
    rows = sortRows(read(), queueColumns(estimates), sorts.get(mode));
    const at = rows.findIndex((r) => ticketName(r.ticket) === name);

    if (at >= 0) {
      selected = at;
    }
  };

  const moveSelected = (move: Move) => {
    const chosen = rows[selected];

    if (chosen?.running) {
      message = "a running check has already started; only waiting checks move";

      return;
    }

    if (!isQueueOrder(sorts.get(mode))) {
      message = "sort by # (queue order) to move checks";

      return;
    }

    if (rows.some((r) => r.ticket.rank === undefined)) {
      message = "an older overbridge has a check queued, so the queue runs in time order until it leaves";

      return;
    }

    try {
      const next = movedOverrides(rows, selected, move, readOverridesForWrite(dir));

      if (next) {
        writeOverrides(dir, next);
      }
    } catch (e) {
      message = `error: could not save the queue order: ${errorMessage(e)}`;
    }

    reload();
  };

  const describe = (r: CheckRow) => stripControl(`${r.ticket.ws}/${r.ticket.repo}: ${r.ticket.command}`);

  const askKill = () => {
    const chosen = rows[selected];

    if (!chosen) {
      return;
    }

    killing = ticketName(chosen.ticket);
    message = `kill ${describe(chosen)}? y to confirm, any other key cancels`;
  };

  const confirmKill = (name: string) => {
    const chosen = rows.find((r) => ticketName(r.ticket) === name);

    if (!chosen) {
      message = "that check already finished";

      return;
    }

    try {
      stopTicket(chosen.ticket, dir);
      message = `killed ${describe(chosen)}`;
    } catch (e) {
      message = `error: could not kill the check: ${errorMessage(e)}`;
    }

    reload();
  };

  return {
    setWindow(label, ms) {
      window = { label, ms };

      if (mode !== ChecksMode.Queue) {
        selected = offset = 0;
        reload();
      }
    },
    show(next) {
      mode = next;
      filter = { ...filter, kind: FilterKind.All };
      selected = 0;
      offset = 0;
      killing = undefined;
      message = "";
      reload();
    },
    lines(height, width) {
      selected = Math.min(selected, Math.max(0, listLength() - 1));
      const body = Math.max(1, height - (isCalls() ? CALLS_CHROME : CHECKS_CHROME));

      if (selected < offset) {
        offset = selected;
      }

      if (selected >= offset + body) {
        offset = selected - body + 1;
      }

      const total = isCalls() ? rawCalls.length : rawRecent.length;
      const view: CallsView = { selected, offset, height, width, message: message || fault, now: Date.now(), windowLabel: windowLabel(), filterNote: filterNote(filter), total };
      const sort = sorts.get(mode);

      if (sort) {
        view.sort = sort;
      }

      if (isCalls()) {
        return renderCalls(calls, callTool(), view);
      }

      return mode === ChecksMode.Queue ? renderChecks(rows, view, estimates) : renderRecent(recent, view);
    },
    key(key) {
      message = "";
      const move = mode === ChecksMode.Queue ? MOVE_KEYS.get(key) : undefined;
      const pending = killing;
      killing = undefined;
      const action = resolve(mode === ChecksMode.Queue ? Keyset.checksQueue : Keyset.checksRecent, key);

      if (mode !== ChecksMode.Queue && (action === Action.Filter || key === "t")) {
        const next = action === Action.Filter ? nextKind(filter, kinds()) : nextThreshold(filter);

        if (next === filter) message = "t sets the threshold of the slow and large filters";
        filter = next;
        selected = offset = 0;
        apply();
      } else if (pending && key === "y") {
        confirmKill(pending);
      } else if (action === Action.Delete) {
        askKill();
      } else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
        selected = moveSelection(action, selected, listLength());
      } else if (action === Action.SortNext || action === Action.SortPrev || action === Action.SortDir) {
        const current = sorts.get(mode);
        const cols = columns();

        sorts.set(mode, action === Action.SortNext ? stepColumn(current, cols, 1) : action === Action.SortPrev ? stepColumn(current, cols, -1) : flipDirection(current, cols));
        reload();
      } else if (move) {
        moveSelected(move);
      } else if (action === Action.Refresh) {
        reload();
      }
    },
    tick() {
      if (mode === ChecksMode.Queue || Date.now() - recentReadMs >= RECENT_POLL_MS) {
        reload();
      }
    },
  };
}
