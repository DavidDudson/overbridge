/**
 * The one key table every list pane shares. A key means the same action in every pane; a pane declares which
 * actions it supports (its keyset) and `resolve` hands back only those, so a key a pane lacks falls through to
 * pane-specific handling. The legend a pane prints is built from the same keyset, so legend and bindings agree.
 *
 * Pure: no I/O, no terminal. Keys are the names `decodeInput` in `term.ts` produces.
 */

export const Action = {
  Down: "down",
  Up: "up",
  Top: "top",
  Bottom: "bottom",
  Enter: "enter",
  In: "in",
  Back: "back",
  Filter: "filter",
  Sort: "sort",
  SortNext: "sort-next",
  SortPrev: "sort-prev",
  SortDir: "sort-dir",
  NextTable: "next-table",
  PrevTable: "prev-table",
  View: "view",
  Source: "source",
  New: "new",
  Open: "open",
  Silence: "silence",
  Delete: "delete",
  Freeze: "freeze",
  Refresh: "refresh",
  Expand: "expand",
  Quit: "quit",
  Post: "post",
  Approve: "approve",
  Dismiss: "dismiss",
} as const;

export type Action = (typeof Action)[keyof typeof Action];

/** Every key bound to an action. The first key of an action is the one the legend shows. */
const KEYS: ReadonlyArray<readonly [Action, readonly string[]]> = [
  [Action.Down, ["j", "down"]],
  [Action.Up, ["k", "up"]],
  [Action.Top, ["g"]],
  [Action.Bottom, ["G"]],
  [Action.Enter, ["enter"]],
  [Action.In, ["l", "right"]],
  [Action.Back, ["escape", "h", "left"]],
  [Action.Filter, ["/"]],
  [Action.Sort, ["s"]],
  [Action.SortNext, [">", "]"]],
  [Action.SortPrev, ["<", "["]],
  [Action.SortDir, ["S"]],
  [Action.NextTable, ["tab"]],
  [Action.PrevTable, ["shift-tab"]],
  [Action.View, ["v"]],
  [Action.Source, ["f"]],
  [Action.New, ["n"]],
  [Action.Open, ["o"]],
  [Action.Silence, ["x"]],
  [Action.Delete, ["d"]],
  [Action.Freeze, ["z"]],
  [Action.Refresh, ["r"]],
  [Action.Expand, [" "]],
  [Action.Quit, ["q", "ctrl-c"]],
  [Action.Post, ["P"]],
  [Action.Approve, ["A"]],
  [Action.Dismiss, ["X"]],
];

const BY_KEY = new Map<string, Action>(KEYS.flatMap(([action, keys]) => keys.map((k) => [k, action] as const)));

/** The action a key means everywhere, or undefined. */
export const actionOf = (key: string): Action | undefined => BY_KEY.get(key);

/** `key`'s action when the pane supports it. */
export function resolve(keyset: readonly Action[], key: string): Action | undefined {
  const action = BY_KEY.get(key);

  return action !== undefined && keyset.includes(action) ? action : undefined;
}

/** The key the legend shows for `action`. */
export const keyOf = (action: Action): string => {
  const key = KEYS.find(([a]) => a === action)?.[1][0];

  if (key === undefined) throw new Error(`no key for ${action}`);

  return key;
};

const KEY_LABEL = new Map([
  ["enter", "⏎"],
  [" ", "␣"],
  ["escape", "esc"],
]);

const keyLabel = (action: Action): string => {
  const key = keyOf(action);

  return KEY_LABEL.get(key) ?? key;
};

/** What each action is called in a legend. `Down`/`Up` print together as `j/k move`; `Top`/`Bottom` as `g/G ends`. */
const WORD: Partial<Record<Action, string>> = {
  [Action.Enter]: "go",
  [Action.In]: "open",
  [Action.Back]: "back",
  [Action.Filter]: "filter",
  [Action.Sort]: "sort",
  [Action.SortDir]: "asc/desc",
  [Action.NextTable]: "table",
  [Action.View]: "view",
  [Action.Source]: "from",
  [Action.New]: "new",
  [Action.Open]: "open in browser",
  [Action.Silence]: "silence",
  [Action.Delete]: "kill",
  [Action.Freeze]: "freeze",
  [Action.Refresh]: "refresh",
  [Action.Expand]: "more",
  [Action.Quit]: "quit",
  [Action.Post]: "post",
  [Action.Approve]: "approve",
  [Action.Dismiss]: "dismiss",
};

/**
 * The legend for a keyset: `j/k move   g/G ends   o open in browser …`. `words` renames an action for one pane
 * (`{ [Action.Delete]: "thaw" }`); an action named there with `""` stays out.
 */
export function legendOf(keyset: readonly Action[], words: Partial<Record<Action, string>> = {}): string {
  return legendEntries(keyset, words).map((e) => `${e.key} ${e.word}`).join("   ");
}

/** One legend item: the key as the legend prints it (`j/k`, `⏎`) and what it does. */
export interface LegendEntry {
  key: string;
  word: string;
}

/** Two keys the legend folds into one item (`j/k`). `word` is the default; `skipEmpty` lets a pane drop the item with `""`. */
interface LegendPair {
  first: Action;
  second: Action;
  word: string;
  skipEmpty: boolean;
}

const LEGEND_PAIRS: readonly LegendPair[] = [
  { first: Action.Down, second: Action.Up, word: "move", skipEmpty: false },
  { first: Action.Top, second: Action.Bottom, word: "ends", skipEmpty: false },
  { first: Action.SortPrev, second: Action.SortNext, word: "column", skipEmpty: true },
];

const PAIRED: ReadonlySet<Action> = new Set(LEGEND_PAIRS.flatMap((p) => [p.first, p.second]));

/** The items `legendOf` joins, so the sidebar's help panel lists the same keys with the same words. */
export function legendEntries(keyset: readonly Action[], words: Partial<Record<Action, string>> = {}): LegendEntry[] {
  const out: LegendEntry[] = [];

  for (const { first, second, word, skipEmpty } of LEGEND_PAIRS) {
    if (keyset.includes(first) && keyset.includes(second) && !(skipEmpty && words[first] === "")) out.push({ key: `${keyLabel(first)}/${keyLabel(second)}`, word: words[first] ?? word });
  }

  for (const action of keyset) {
    if (PAIRED.has(action)) continue;
    const word = words[action] ?? WORD[action];

    if (word) out.push({ key: keyLabel(action), word });
  }

  return out;
}

/** The row `selected` moves to for a movement action; unchanged for any other. `length` is the list's length. */
export function moveSelection(action: Action | undefined, selected: number, length: number): number {
  const last = Math.max(0, length - 1);

  if (action === Action.Down) return Math.min(last, selected + 1);

  if (action === Action.Up) return Math.max(0, selected - 1);

  if (action === Action.Top) return 0;

  if (action === Action.Bottom) return last;

  return selected;
}

/** Every binding, for the tests: no key may mean two actions. */
export const allBindings = (): ReadonlyArray<readonly [Action, readonly string[]]> => KEYS;

const A = Action;

/**
 * What each pane supports, in legend order. Keys the table has no action for (perf's `b` group-by and `w` window,
 * checks' `K/J` ticket move) stay in their pane and are appended to its legend there.
 */
export const Keyset = {
  prs: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.Expand, A.NextTable, A.Open, A.Silence, A.Refresh, A.Quit],
  reviews: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.Expand, A.NextTable, A.View, A.Post, A.Approve, A.Dismiss, A.Open, A.Sort, A.Silence, A.Refresh, A.Quit],
  worklist: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.In, A.New, A.Open, A.Filter, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Silence, A.View, A.Refresh, A.Quit],
  worklistDetail: [A.New, A.Open, A.Back, A.Quit],
  checksQueue: [A.Down, A.Up, A.Top, A.Bottom, A.Delete, A.View, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  checksRecent: [A.Down, A.Up, A.Top, A.Bottom, A.Filter, A.View, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfDashboard: [A.Down, A.Up, A.Top, A.Bottom, A.NextTable, A.PrevTable, A.View, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfSessions: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfCommands: [A.Down, A.Up, A.Top, A.Bottom, A.Filter, A.View, A.Source, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfHooks: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfTimeouts: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfDenials: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfHuman: [A.Down, A.Up, A.Top, A.Bottom, A.Filter, A.View, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfErrors: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfUsage: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfMachine: [A.Down, A.Up, A.Top, A.Bottom, A.View, A.Refresh, A.Quit],
  perfFindings: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfReviews: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.View, A.Sort, A.Source, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  perfProcs: [A.Down, A.Up, A.Top, A.Bottom, A.Expand, A.View, A.Sort, A.SortPrev, A.SortNext, A.SortDir, A.Refresh, A.Quit],
  frozen: [A.Down, A.Up, A.Top, A.Bottom, A.Freeze, A.View, A.Refresh, A.Quit],
  explore: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.Quit],
  requests: [A.Down, A.Up, A.Top, A.Bottom, A.Approve, A.Delete, A.Quit],
  localReview: [A.Down, A.Up, A.Top, A.Bottom, A.Enter, A.Freeze, A.Delete, A.Refresh, A.Quit],
} as const satisfies Record<string, readonly Action[]>;

/**
 * Keys `overbridge top press` accepts and the multiplexer chord binds: every key a top-panel button can have
 * (`1`-`9` apps, `i p u w c` links, `e` editor, `t` `D` panes, `C` Cleanup, `b` back, `y` ready/draft, `m` merge)
 * plus the panel's `r` refresh and `o` open.
 */
export const PRESS_KEYS: readonly string[] = [..."123456789", ..."ipuwcetDCbymro"];

/**
 * Keys a button of the top panel may not take: every key of the table, `a` (the sidebar's next-tab) and the
 * panel's own `r` refresh, `o` open, `L` log, `q` quit. Buttons use what is left (`i p u w c e t D C b m y`, digits).
 */
export const RESERVED_KEYS: ReadonlySet<string> = new Set([...KEYS.flatMap(([, keys]) => keys.filter((k) => k.length === 1)), "a", "L"]);
