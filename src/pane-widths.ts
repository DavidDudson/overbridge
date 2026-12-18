/**
 * The tab layout's widths, as a pure plan: the sidebar holds `SIDEBAR_PERCENT` of the window and the rest is split
 * evenly between the Claude pane and the diff pane beside it. tmux keeps pane sizes proportional on a resize and hands a
 * closed or opened pane's space to one neighbour, so the layout drifts; `planWidths` says what to set to bring it back.
 */
export const SIDEBAR_PERCENT = 25;

/** Rows the top panel starts with, and its floor: the frame's two borders and the row of launchers. */
export const TOP_ROWS = 3;

/** Rows the turns panel starts with, before it has said how many it needs. */
export const TURNS_ROWS = 6;

/** The most rows the turns panel takes; a longer list scrolls inside it. */
export const TURNS_MAX_ROWS = 12;

/** Rows the agent pane keeps at least, whatever the panels above it ask for. */
const CLAUDE_MIN_ROWS = 8;

/** One pane as the multiplexer reports it, with the width of the window it sits in. */
export interface PaneBox {
  id: string;
  window: string;
  windowWidth: number;
  title: string;
  left: number;
  width: number;
  /** Whether this is the window its session shows; only given by the multiplexer's own reader. */
  active?: boolean;
  /** Rows of the window and of the pane's content, and the rows the pane asked for (`@rows`); only given by the multiplexer's own reader. */
  windowHeight?: number;
  height?: number;
  wantRows?: number;
}

/** Set pane `id` to `height` rows. */
export interface HeightStep {
  id: string;
  height: number;
}

/** Set pane `id` to `width` columns. */
export interface WidthStep {
  id: string;
  width: number;
}

const SIDEBAR_TITLE = "sidebar";
const TOP_TITLE = "top";

/** True when the window the session shows is not yet as wide as the client, so its size is still settling. */
export const activeIsStale = (panes: PaneBox[], clientWidth: number): boolean => panes.some((p) => p.active === true && p.windowWidth !== clientWidth);

const isKind = (p: PaneBox, kind: "claude" | "diff") => p.title.endsWith(` · ${kind}`);

/** The sidebar's columns in a window `windowWidth` wide: the same share tmux's `-l 25%` gives. */
export const sidebarWidth = (windowWidth: number) => Math.floor((windowWidth * SIDEBAR_PERCENT) / 100);

/**
 * The resizes that fix each window's widths, in the order to apply them (the sidebar first, so Claude's share is
 * measured in what is left). A window with no sidebar is left alone; one with no diff beside Claude gets the sidebar only.
 * A step is left out when the pane already has that width.
 *
 * With `clientWidth` (the attached client's columns), a window of any other width is left alone: it has not been sized to the
 * client yet (a tab opened while detached stays 80 columns until shown), so its widths would be fitted to a size it is about
 * to lose and tmux's proportional resize would then drift them.
 */
export function planWidths(panes: PaneBox[], clientWidth?: number): WidthStep[] {
  const steps: WidthStep[] = [];
  const windows = new Map<string, PaneBox[]>();

  for (const p of panes) {
    const group = windows.get(p.window);

    if (group) group.push(p);
    else windows.set(p.window, [p]);
  }

  for (const group of windows.values()) {
    const sidebar = group.find((p) => p.title === SIDEBAR_TITLE && p.left === 0);

    if (!sidebar) continue;
    const total = sidebar.windowWidth;

    if (clientWidth !== undefined && total !== clientWidth) continue;
    const side = sidebarWidth(total);

    const sidebarMoves = sidebar.width !== side;

    if (sidebarMoves) steps.push({ id: sidebar.id, width: side });
    const claude = group.find((p) => isKind(p, "claude"));
    const diff = group.find((p) => isKind(p, "diff"));

    if (!claude || !diff || diff.left <= claude.left) continue;
    // a border cell sits after the sidebar and another between Claude and the diff; Claude takes the smaller half
    const content = total - side - 2;
    const want = Math.floor(content / 2);

    // moving the sidebar changes its neighbour's width, so the measured widths are stale and Claude is set regardless
    if (want < 1) continue;

    if (sidebarMoves || claude.width !== want || diff.width !== content - want) steps.push({ id: claude.id, width: want });
  }

  return steps;
}

const clamp = (n: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, n));

/**
 * The resizes that give the top panel and the turns panel the rows they asked for (`wantRows`), in the order to apply
 * them (top first). The agent pane takes whatever is left, so it fills the height. A panel with no `wantRows` yet is left as it opened. The top panel never takes more than a third
 * of the window, the turns panel no more than `TURNS_MAX_ROWS`, and the agent keeps `CLAUDE_MIN_ROWS`. A window not as
 * wide as the client is left alone, as in `planWidths`; a step is left out when the pane already has that height.
 */
export function planHeights(panes: PaneBox[], clientWidth?: number): HeightStep[] {
  const windows = new Map<string, PaneBox[]>();

  for (const p of panes) windows.set(p.window, [...(windows.get(p.window) ?? []), p]);

  return [...windows.values()].flatMap((group) => windowHeights(group, clientWidth));
}

/** The height steps of one window's panes, empty when it lacks a panel or is not as wide as the client. */
function windowHeights(group: PaneBox[], clientWidth: number | undefined): HeightStep[] {
  const sidebar = group.find((p) => p.title === SIDEBAR_TITLE && p.left === 0);
  const top = group.find((p) => p.title === TOP_TITLE && p.left > 0);
  const turns = group.find((p) => p.title.endsWith(" · turns"));
  const claude = group.find((p) => isKind(p, "claude"));

  if (!sidebar || !top || !claude || !top.windowHeight) return [];

  if (clientWidth !== undefined && sidebar.windowWidth !== clientWidth) return [];

  const steps: HeightStep[] = [];
  const rows = top.windowHeight;
  // a panel that has not said what it needs keeps the size it opened with
  const topWant = clamp(top.wantRows ?? top.height ?? TOP_ROWS, 1, Math.max(1, Math.floor(rows / 3)));

  if (top.wantRows !== undefined && top.height !== topWant) steps.push({ id: top.id, height: topWant });

  if (!turns || turns.wantRows === undefined) return steps;
  // the turns panel's border row and the agent's each take one row of what is left
  const room = rows - topWant - CLAUDE_MIN_ROWS - 2;
  const turnsWant = clamp(turns.wantRows, 1, Math.max(1, Math.min(TURNS_MAX_ROWS, room)));

  if (turns.height !== turnsWant) steps.push({ id: turns.id, height: turnsWant });

  return steps;
}
