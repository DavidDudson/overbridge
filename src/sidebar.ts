import { ADMIN_MARK, isAdmin } from "./admin";
import { createPanePainter, guardPane } from "./pane-paint";
import { coalesce, onResize } from "./frame-budget";
import { reportError } from "./engine-error";
import { createErrorHintReader } from "./error-hint";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type BarCell, barText, type Progress, reviewNote, sectionStep, STAGE_LABEL, StageGroup } from "./progress";
import { readLocalFacts } from "./progress-facts";
import { createStageTracker } from "./stage-track";
import { ATTENTION, type AgentState, glyphFor, readAgentDetail, readTooling, sessionEndedForGood, UNKNOWN_GLYPH } from "./agent-state";
import { DiffSeed, ensureAgentPane, seedDiffPane } from "./agent-keep";
import { iceboxHint } from "./icebox-suggest";
import { type SidebarLayout, sidebarLayout } from "./config";
import { prHealthInput, timeTint, titleTone } from "./card-look";
import { type CardView, detailRows, isExpanded, promptWithHint, viewFor } from "./sidebar-card";
import { layoutOf, readLayoutChoice, toggleLayoutChoice } from "./sidebar-layout-choice";
import { recentToolCalls } from "./history-tail";
import { createReaper, type ReapResult } from "./auto-remove";
import { requireWs } from "./commands";
import { awaitsLocalReview, liveMark, markText } from "./cleanup-mark";
import { type QueueView, readQueue } from "./check-queue";
import { CleanupCause, type CleanupRecord, finishedAs, FinishedAs, lastStage, recentlyFinished } from "./cleanup-log";
import { Motion, sidebarMotion } from "./config";
import { animate } from "./sidebar-motion";
import { sortBy } from "./sort-mode";
import { compareByDecor, type Decor, type DecorBadge, decorError, fitWithBadges, type DecorInput, type DecorInputRepo, type DecorInputRow, type DecorRecord, decoratorsGiving, decorOf, decorSortId, groupOrder, isDecorSort, nextGrouping, nextSidebarSort, NO_GROUP, offeredGrouping, offeredSort, type SidebarSort, sidebarSortLabel, specsFor } from "./decorators";
import { configuredDecorators, decorateTick } from "./decorators-run";
import type { DecoratorSpec } from "./project-config";
import { badgeColor, badgeLabel, badgeOf, badgeText, type TabBadge } from "./tab-badge";
import { readBadge } from "./tab-badge-read";
import { metaDir, selfCommand } from "./paths";
import { obdOwnsWatch } from "./pass-owner";
import { pidAlive } from "./proc";
import { type Gauge, gaugeText, readGauge, readReceipt, type Receipt, receiptText } from "./gauge";
import { type Limits, limitRows, readLimits } from "./limits";
import { configuredWorkingHours } from "./working-hours-config";
import type { WorkingHours } from "./working-hours";
import { ORCHESTRATION_TABS, type OrchestrationTab, orchestrationTab } from "./orchestration";
import { ensureOrchestrationTabs } from "./orchestration-keep";
import { moveWithHistory, readHistory, Travel, travel, visit } from "./sidebar-history";
import { type Held, keptFindings, readHeld } from "./review-held";
import { isIceboxed, isRemoving, isWorkspaceState, RemovalBlock, readState, type Removing, type State, tryReadState, watchState, type WorkspaceState, workspaceFault } from "./state";
import { subscribeEvents } from "./events-client";
import { serverOwnsSweep } from "./server-client";
import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { claimSweep, createSweepTrigger, startSweep } from "./sweep-trigger";
import { createFinisher, Finish } from "./finish";
import { isResting, watchedWorkspaces } from "./watch";
import { stackBranches } from "./stack";
import { WATCH_STARTUP_MS, WATCH_TICK_MS, watchTurn } from "./watch-trigger";
import { readPriorityReportCached } from "./cpu-priority";
import { readAsleepCached } from "./pressure-state";
import { startPriorityPass } from "./cpu-priority-run";
import { bold, boxBottom, boxDivider, boxRow, boxTop, type Color, colorize, decodeInput, dim, ENTER_SCREEN, fit, fitTail, frame, type Input, inverse, LEAVE_SCREEN, stripControl, textWidth } from "./term";
import { beginRemoval } from "./remove";
import { cardId, cardLabel, CLEANUP_ARM_MS, pressCleanup, readTopCacheChecked, type PrStatus, type TopCache } from "./top";
import { defaultMux, type Mux } from "./mux";
import { focusClaude, openArtifactsOverlay } from "./panes";
import { currentTab, tabOrder } from "./tab";
import { isFocused, readView, shouldPoll } from "./mux-view";
import { publishDigits } from "./digits";
import { errorMessage, isRecord, naturalSort } from "./util";
import { overbridgeVersion } from "./version";
import { ICON } from "./icons";
import { CardFeed, CardLane, cardLane, colorOf, progressOfCard, type StateCard, readCards } from "./state-card";
import { helpGroups } from "./help-keys";
import { type Prompt, promptChunk, promptLine, PromptStepKind } from "./prompt";
import { type BindingRow, type BindingStep, createBindingController } from "./binding-controller";
import { sidebarTarget } from "./bindings";
import { bindingSource, runBinding } from "./bindings-run";
import { borderLabel, helpKeyStep, helpLines, panelRows, renderHelp, scrollHelp } from "./help-panel";

import { ARTIFACTS_KEY, DIGIT_MS, FOCUS_KEY, FREEZE_KEY, GROUP_KEY, KILL_KEY, LAYOUT_KEY, NEW_KEY, NEXT_KEY, PERF_KEY, PERF_TAB, REVIEW_KEY, SORT_KEY } from "./sidebar-keys";
import { pendingProposals } from "./change-proposal-store";
import { proposalsText } from "./change-proposal";

// the keys keep their old public path
export { GROUP_KEY, KILL_KEY, PERF_KEY, PERF_TAB } from "./sidebar-keys";

/**
 * The vertical tab sidebar. Every tab runs its own copy, which marks its own tab as current.
 * Moving to another tab switches there and focuses that tab's sidebar, so the next keypress
 * keeps stepping.
 */

const POLL_MS = 1_000;

/** The sidebar frame an entry is drawn in. */
export const Section = { Orchestration: "orchestration", Workspaces: "workspaces", LocalReview: "local review", Reviews: "reviews", Watching: "watching" } as const;

export type Section = (typeof Section)[keyof typeof Section];

/** The divided groups of the Workspaces frame, top to bottom. */
export const Lane = { Waiting: "waiting", Checking: "checking", Watching: "watching", Working: "working", NeedsYou: "needs you", LocalReview: "awaiting local review", Stopped: "stopped", Reviews: "reviews" } as const;

export type Lane = (typeof Lane)[keyof typeof Lane];

const LANE_ORDER: readonly Lane[] = [Lane.Waiting, Lane.Checking, Lane.Watching, Lane.Working, Lane.NeedsYou, Lane.LocalReview, Lane.Stopped, Lane.Reviews];

/** The glyph of a workspace whose checks wait in the queue. */
export const WAITING_GLYPH = ICON.Hourglass;

const LANE_GLYPH: Record<Lane, string> = { [Lane.Waiting]: WAITING_GLYPH, [Lane.Checking]: "▶", [Lane.Watching]: ICON.Watching, [Lane.Working]: ICON.Cog, [Lane.NeedsYou]: ICON.Hand, [Lane.LocalReview]: "◇", [Lane.Stopped]: "■", [Lane.Reviews]: "◎" };

export interface Entry {
  /** The tmux tab name: a workspace, or an orchestration tab such as `@root`. */
  tab: string;
  section: Section;
  /** Agent state glyph. */
  glyph: string;
  state?: AgentState | undefined;
  /** Item id and title when known, else the workspace name. */
  label: string;
  /** An admin workspace: marked on its card, and never reaped. */
  admin?: boolean;
  /** The work item id alone (`#12`, `ENG-123`), which a compact card shows in place of the label. */
  itemId?: string;
  /** Why the last background removal failed; replaces the status line. */
  error?: string;
  /** Why the merged-PR sweep kept this workspace; replaces the agent status line. */
  blocked?: RemovalBlock;
  /** The session ended, but uncommitted or unpushed work keeps the workspace. */
  unsaved?: boolean;
  /** The agent's live cleanup recommendation (reason, then filed items): it ended with no PR to ship. */
  cleanup?: string;
  localReview?: string;
  /** Stacked PRs of this workspace, bottom first, with the claimed one's number; one compact line each. */
  stacks?: { prs: number[]; current: number; reached?: Record<number, string> }[];
  /** Its claimed PRs with their state, for the expanded card. */
  prs?: { number: number; status: PrStatus }[];
  /** This entry could not be read: a bad cache or state record, or a reader that threw. Replaces the status line. */
  fault?: string;
  /** Where the work is in its lifecycle (`check fixes · lint`, `implement (stack 2/3)`, ...): the text after the progress bar. */
  task?: string;
  /** The lifecycle as cells, drawn as the bar on the status line (`src/progress.ts`). */
  progress?: Progress;
  /** The last local review in words, which the task line carries after the bar's stage. */
  localNote?: string;
  /** Its draft PRs have sat idle past `icebox.idle-days`: a suggestion to icebox it, never done automatically. */
  idleHint?: string;
  /** From the agent's state record (see `AgentRecord`). */
  since?: number;
  tool?: string;
  agents?: number;
  /** The clock `animate` stamped on a card that moves; unset draws it still. */
  at?: number;
  /** Its top cache is older than `STALE_CACHE_MS`: the card is dimmed. */
  stale?: boolean;
  /** Context window use, on a busy card. */
  gauge?: Gauge;
  /** The last finished turn, on the selected card only. */
  receipt?: Receipt;
  /** A PR-listing tab: how many it lists and an icon per PR for what it needs. Replaces the status line. */
  badge?: TabBadge;
  /** A stopped agent's verdict (`src/finish.ts`): finished, or stalled with work left, which wants you. */
  finish?: Finish;
  /** What the server's state machine says of this workspace: its headline and chips (`src/state-card.ts`). */
  card?: StateCard;
  /** A workspace's check queue class icon; it leads the status line, under the agent glyph. */
  priorityIcon?: string;
  /** Its class rose, but processes started under the old class keep their nice until they restart. */
  priorityStuck?: boolean;
  /** The machine-pressure loop stopped one of its build trees; it resumes when the machine is calm. */
  asleep?: boolean;
  /** How many of its checks run and wait in the queue. */
  checks?: { running: number; waiting: number };
  /** The agent is running a command that is not a check. */
  tooling?: boolean;
  /** On the Orchestrator's card: how many workspaces are watched and how many want you (`withCounts`). */
  counts?: { watching: number; needsYou: number; kinds: [string, number][] };
  /** What the turn is after (`resolving feedback`): replaces the stage section on the status line. */
  goal?: string;
  /** The tool call running now, and when it began. */
  action?: string;
  actionSince?: number;
  proposals?: number;
  /** What the root config's decorators said about this workspace: badges, sort values and groups (`src/decorators.ts`). */
  decor?: Decor;
  /** The heading this card sits under while the sidebar groups by a decorator (`GROUP_KEY`); unset groups it by lane. */
  group?: string;
}

export { sidebarLabel, stripConventional } from "./top";

/** The agent-detail fields a card copies: set only when the detail has them. */
const detailFields = (detail: ReturnType<typeof readAgentDetail>): Partial<Entry> => {
  if (!detail) return {};
  const out: Partial<Entry> = {};

  if (detail.since !== undefined) out.since = detail.since;

  if (detail.agents) out.agents = detail.agents;

  if (detail.goal) out.goal = detail.goal;

  if (detail.action) out.action = detail.action;

  if (detail.actionSince !== undefined) out.actionSince = detail.actionSince;

  return out;
};

const entryFor = (tab: string, section: Section, label: string, badge?: TabBadge): Entry => {
  const detail = readAgentDetail(tab);
  const proposals = pendingProposals(metaDir(), tab);
  const state: AgentState | undefined = proposals > 0 ? "waiting" : detail?.state;

  const entry: Entry = { tab, section, glyph: glyphFor(state), state, label: badge ? badgeLabel(label, badge) : label };

  if (badge) entry.badge = badge;

  if (proposals > 0) entry.proposals = proposals;

  if (detail?.tool && proposals === 0) entry.tool = detail.tool;

  return { ...entry, ...detailFields(detail) };
};

/** Records each workspace's moves between stages in its history, for the perf tab and the stats export. */
const stageTracker = createStageTracker();

/** A top cache older than this dims its card: the PR and title data on it may be out of date. */
export const STALE_CACHE_MS = 15 * 60_000;

/** Whether a cache written at `at` is stale at `now`; a cache with no time is not judged. */
export const cacheIsStale = (at: number | undefined, now: number): boolean => at !== undefined && at > 0 && now - at > STALE_CACHE_MS;

/** A card for an entry that could not be read: its label and why, no agent state. */
const faultEntry = (tab: string, section: Section, fault: string, label = tab): Entry => ({ tab, section, glyph: UNKNOWN_GLYPH, label, fault });

/** `build()`'s entry, or a fault card when it throws, so one bad tab never costs the whole list. */
function guardedEntry(tab: string, section: Section, build: () => Entry, label = tab): Entry {
  try {
    return build();
  } catch (e) {
    return faultEntry(tab, section, errorMessage(e), label);
  }
}

/** The stacks in `cache`: each claimed stacked PR's layers, bottom first. */
export const stacksOf = (cache: Pick<TopCache, "links">): NonNullable<Entry["stacks"]> =>
  cache.links.flatMap((l) => (l.pr && l.pr.stack.length > 1 && l.pr.claimed !== false ? [{ prs: l.pr.stack, current: l.pr.number, reached: layerGlyphs(cache, l.pr.repo, l.pr.stack) }] : []));

/** One glyph per stack layer for the group its PR has reached: local ◔, remote ◑, people ◕, land ●. A layer with no link shows none. */
function layerGlyphs(cache: Pick<TopCache, "links">, repo: string, prs: readonly number[]): Record<number, GroupGlyph> {
  return Object.fromEntries(prs.flatMap((n) => {
    // PR numbers repeat across repos, so a layer matches on both
    const link = cache.links.find((l) => l.pr?.repo === repo && l.pr.number === n);

    return link?.pr ? [[n, GROUP_GLYPH[groupOfStatus(link.status, link.pr.draft, link.pr.behind)]]] : [];
  }));
}

/** The group a PR has reached, read from its status alone: a draft or a run of checks is remote, a mergeable, merged, conflicting or behind PR is landing, the rest waits on people. */
function groupOfStatus(status: PrStatus | undefined, draft: boolean, behind: boolean | undefined): StageGroup {
  if (status === "merged" || status === "mergeable" || status === "conflict" || behind) return StageGroup.Land;

  return draft || status === "failing" || status === "pending" || status === undefined || status === "unknown" ? StageGroup.Remote : StageGroup.People;
}

const GROUP_GLYPH = { [StageGroup.Local]: "◔", [StageGroup.Remote]: "◑", [StageGroup.People]: "◕", [StageGroup.Land]: "●" } as const satisfies Record<StageGroup, string>;

type GroupGlyph = (typeof GROUP_GLYPH)[StageGroup];

/** The claimed PRs in `cache` with their state. */
export const prsOf = (cache: Pick<TopCache, "links">): NonNullable<Entry["prs"]> =>
  cache.links.flatMap((l) => (l.pr && l.pr.claimed !== false ? [{ number: l.pr.number, status: l.status ?? "unknown" }] : []));

/** `stack 12·[13]·14`: the claimed layer in brackets, layers in order bottom to top. */
const stackText = (s: { prs: number[]; current: number; reached?: Record<number, string> }) =>
  `stack ${s.prs.map((n) => `${n === s.current ? `[${n}]` : String(n)}${s.reached?.[n] ?? ""}`).join("·")}`;

/**
 * The card for workspace `ws` whose state record is `w`: a fault card when the record or its top cache is malformed.
 * `w` has the type `State` declares, but a state file can hold anything, so `workspaceFault` checks it at runtime.
 */
/** The card line of a review environment: its status and, once prepared, how many findings are held and will be sent. */
export function reviewLine(r: NonNullable<WorkspaceState["review"]>, held: Held | undefined): string {
  const base = `review ${r.slug}#${r.pr}`;

  if (r.status === "preparing" || r.status === "queued") return `${base} · preparing`;

  if (r.status === "approved" || r.status === "posted") return `${base} · ${r.status}`;

  return held ? `${base} · ${keptFindings(held).length}/${held.findings.length} held` : `${base} · ready`;
}

/** The agent's cleanup recommendation while it still holds: HEAD unmoved since the mark and no PR claimed. Reads git files, never runs git. */
function cleanupText(ws: string, w: WorkspaceState): string | undefined {
  const mark = w.cleanup;

  return mark && liveMark(ws, w, mark) ? markText(mark) : undefined;
}

const localReviewText = (ws: string, w: WorkspaceState): string | undefined => (awaitsLocalReview(ws, w) ? w.localReview?.summary : undefined);

const restsInLocalReview = (e: Pick<Entry, "section" | "state">): boolean => e.section === Section.LocalReview && isResting(e.state);

/** `{ [key]: value }` when `value` is set, else nothing: one optional card field, for spreading into a card. */
const when = <K extends keyof Entry>(key: K, value: Entry[K] | false | "" | undefined): Partial<Entry> => (value ? { [key]: value } : {});

type CheckedCache = ReturnType<typeof readTopCacheChecked>["cache"];

/** The card fields that come from the top cache: its fault, age, links and hints. */
function cacheFields(ws: string, cache: CheckedCache, fault: string | undefined): Partial<Entry> {
  const stacks = stacksOf(cache);
  const prs = prsOf(cache);

  return {
    ...when("itemId", cardId(cache)),
    ...when("stale", !fault && cacheIsStale(cache.at, Date.now())),
    ...when("stacks", stacks.length > 0 && stacks),
    ...when("prs", prs.length > 0 && prs),
    ...when("fault", fault),
    ...when("idleHint", fault ? undefined : iceboxHint(ws, cache)),
    ...when("priorityIcon", !fault && cache.priorityIcon),
  };
}

/** The card fields of a workspace record: a failed removal, a cleanup mark, a local review, the priority and sleep flags. */
function recordFields(ws: string, w: WorkspaceState): Partial<Entry> {
  return {
    ...when("error", w.removeError),
    ...when("blocked", w.removalBlocked),
    ...when("cleanup", cleanupText(ws, w)),
    ...when("localReview", localReviewText(ws, w)),
    ...when("priorityStuck", Boolean(readPriorityReportCached().workspaces[ws]?.stuck)),
    ...when("asleep", readAsleepCached().has(ws)),
  };
}

/** The card fields only a working card has, read only while it works. */
function busyFields(ws: string, entry: Entry): Partial<Entry> {
  const busy = entry.state === "busy";

  return { ...when("gauge", busy ? readGauge(ws) : undefined), ...when("tooling", busy && readTooling(ws)) };
}

function workspaceEntry(ws: string, w: WorkspaceState, section: Section = Section.Workspaces): Entry {
  const recordFault = workspaceFault(w);

  if (recordFault !== undefined) {
    return faultEntry(ws, section, recordFault);
  }

  const { cache, fault } = readTopCacheChecked(ws);
  const entry = entryFor(ws, section, cardLabel(ws, cache));
  const local = fault ? undefined : readLocalFacts(ws);

  return {
    ...entry,
    ...when("admin", isAdmin(w)),
    ...when("label", isAdmin(w) && `${ADMIN_MARK} ${entry.label}`),
    ...busyFields(ws, entry),
    ...cacheFields(ws, cache, fault),
    ...when("task", w.review ? reviewLine(w.review, readHeld(ws)) : undefined),
    ...when("localNote", reviewNote(local?.review, Date.now())),
    ...recordFields(ws, w),
  };
}

/** `list` with the last-turn receipt on `self`'s card, the one this pane shows selected; a busy or unreadable card has none. */
export const withReceipt = (list: Entry[], self: string, read: (ws: string) => Receipt | undefined = readReceipt): Entry[] =>
  list.map((e) => {
    const receipt = e.tab === self && !e.fault && e.state !== "busy" ? read(e.tab) : undefined;

    return receipt ? { ...e, receipt } : e;
  });

/** Whether decorators see `e`: a workspace card, not an orchestration tab, an admin workspace or a review environment. */
const isDecorated = (e: Entry): boolean => e.section !== Section.Orchestration && e.section !== Section.Reviews && !e.admin;

/**
 * What a decorator is given: the workspace cards it sees (`isDecorated`), by name, with each one's claims from `state`.
 * Only what the cards already show, so nothing is read for it.
 */
export function decorInput(list: readonly Entry[], state: State): DecorInput {
  const rows = list.flatMap((e): DecorInputRow[] => {
    if (!isDecorated(e)) return [];
    const w = state.workspaces[e.tab];
    const claims = isWorkspaceState(w) ? Object.entries(w.repos).sort(([a], [b]) => naturalSort(a, b)) : [];

    const repos = claims.map(([repo, c]) => {
      const claim: DecorInputRepo = { repo };

      if (c.branch) claim.branch = c.branch;

      if (c.pr !== undefined) claim.pr = c.pr;

      return claim;
    });

    const row: DecorInputRow = { name: e.tab, title: e.label, repos };
    const lane = laneOf(e);

    if (e.itemId) row.item = e.itemId;

    if (e.state) row.agent = e.state;

    if (lane) row.lane = lane;

    return [row];
  });

  return { workspaces: rows.sort((a, b) => naturalSort(a.name, b.name)) };
}

/** `list` with each decorated card's decor from the records of `specs`. */
export const withDecor = (list: Entry[], specs: readonly DecoratorSpec[], records: ReadonlyMap<string, DecorRecord | undefined>): Entry[] =>
  list.map((e) => {
    const decor = isDecorated(e) ? decorOf(specs, records, e.tab) : undefined;

    return decor ? { ...e, decor } : e;
  });

/**
 * The sidebar's decorate turn. `specs` is read on every poll (it is cached), so a config change applies; with none
 * configured it returns undefined at once, so nothing is read and nothing runs. `tick` starts the due decorators.
 */
export function decorateReader(specs: () => readonly DecoratorSpec[], tick: typeof decorateTick = decorateTick): (list: Entry[], state: State) => Decorated | undefined {
  return (list, state) => {
    const configured = specs();

    if (!configured.length) return undefined;
    const records = tick(configured, decorInput(list, state));
    const decorated = withDecor(list, configured, records);
    const error = decorError(configured, records);

    return error ? { list: decorated, error } : { list: decorated };
  };
}

/** The removal in flight on `w`, else undefined; a malformed record has none. */
const removingRecord = (w: WorkspaceState | undefined, now = Date.now()): Removing | undefined =>
  isWorkspaceState(w) && w.removing && isRemoving(w, now) ? w.removing : undefined;

/** Whether `w` is iceboxed: it has no tab, so it gets no card and no digit. A malformed record is never one. */
const isIced = (workspaces: State["workspaces"], ws: string): boolean => {
  try {
    const w = workspaces[ws];

    return isWorkspaceState(w) && isIceboxed(w);
  } catch {
    return false; // a record that throws is a card to show, never one to hide
  }
};

/**
 * Whether `workspaces[ws]` hides its workspace as being removed. Reading the record and checking its worker's pid
 * both happen inside the guard: a record that throws is a card to show, never one to hide.
 */
const hiddenByRemoval = (workspaces: State["workspaces"], ws: string): boolean => {
  try {
    return removingRecord(workspaces[ws]) !== undefined;
  } catch {
    return false;
  }
};

/**
 * The orchestration tabs, then every workspace in tab order, so the Alt+digit keys match the digits shown.
 * Only workspaces have digits: the generated layout opens the orchestration tabs first, and digits count from the first workspace.
 * Each card is built on its own: a workspace whose files are bad or whose readers throw gets a fault card.
 */
export function entries(order: string[] = tabOrder(), state: State = readState(), queue?: QueueView): Entry[] {
  const workspaces = state.workspaces;
  const ordered = workspaceOrder(order, state);

  return [
    ...ORCHESTRATION_TABS.map((t) => guardedEntry(t.tab, Section.Orchestration, () => orchestrationEntry(t, queue), t.label)),
    ...ordered.map(({ ws, section }) => {
      const e = guardedEntry(ws, section, () => workspaceEntry(ws, workspaces[ws]!, section));
      const checks = checksOf(queue, ws);

      return checks ? { ...e, checks } : e;
    }),
  ];
}

/** The workspaces with a card, in the order the sidebar lists them (and numbers them): the main list, review environments, then watched ones. */
export function workspaceOrder(order: string[], state: State): { ws: string; section: Section }[] {
  const workspaces = state.workspaces;
  const names = Object.keys(workspaces).filter((ws) => !hiddenByRemoval(workspaces, ws) && !isIced(workspaces, ws)).sort(naturalSort);

  const rank = (ws: string) => { const i = order.indexOf(ws);

 return i < 0 ? order.length : i; };

  const watched = watchedOf(state);

  const sectionOf = (ws: string) => {
    try {
      const w = workspaces[ws];

      if (w?.review) {
        return Section.Reviews;
      }

      if (w && localReviewText(ws, w) !== undefined) {
        return Section.LocalReview;
      }

      return watched.has(ws) ? Section.Watching : Section.Workspaces;
    } catch {
      // a card whose state cannot be read stays in the main list, where its fault card shows
      return Section.Workspaces;
    }
  };

  const byTab = names.toSorted((a, b) => rank(a) - rank(b));

  // watched workspaces follow the rest, under their own Watching header
  return [Section.Workspaces, Section.LocalReview, Section.Reviews, Section.Watching].flatMap((section) => byTab.filter((ws) => sectionOf(ws) === section).map((ws) => ({ ws, section })));
}

/** An orchestration tab's card: a list tab's badge, or for one with an agent (the Orchestrator) its last turn. */
function orchestrationEntry(t: OrchestrationTab, queue: QueueView | undefined): Entry {
  const entry = entryFor(t.tab, Section.Orchestration, t.label, readBadge(t.tab, { queue }));

  if (t.pane !== undefined || entry.state === "busy") {
    return entry;
  }

  const receipt = readReceipt(t.tab);

  return receipt ? { ...entry, receipt } : entry;
}

/** How many of `ws`'s checks run and wait; undefined for none. */
export const checksOf = (queue: QueueView | undefined, ws: string): Entry["checks"] => {
  const running = queue?.running.filter((t) => t.ws === ws).length ?? 0;
  const waiting = queue?.waiting.filter((t) => t.ws === ws).length ?? 0;

  return running || waiting ? { running, waiting } : undefined;
};

/** A watch entry in a state file of any shape: the sidebar never lets one bad entry cost the list. */
const watchedOf = (state: State): Set<string> => {
  try {
    return watchedWorkspaces({ watching: isRecord(state.watching) ? state.watching : {}, workspaces: state.workspaces }, stackBranches);
  } catch {
    return new Set();
  }
};

/** Whether `e`'s agent wants you: its card heads with something pending or failing, or it stopped with work left. A card in local review rests there. */
export const wantsYou = (e: Pick<Entry, "state" | "finish" | "section" | "card">): boolean => {
  if (restsInLocalReview(e)) return false;

  return e.finish === Finish.Stalled || (e.card !== undefined && cardLane(e.card) === CardLane.NeedsYou);
};

const LANE_OF_CARD: Record<CardLane, Lane> = {
  [CardLane.NeedsYou]: Lane.NeedsYou,
  [CardLane.Checking]: Lane.Checking,
  [CardLane.Waiting]: Lane.Waiting,
  [CardLane.Watching]: Lane.Watching,
  [CardLane.Working]: Lane.Working,
  [CardLane.Stopped]: Lane.Stopped,
};

/** The group `e` sits in; undefined for an orchestration tab. What wants you comes first, then the card's own group; a watched workspace that is working or at rest stays under Watching. A card the server has not sent sits with the stopped. */
export function laneOf(e: LaneFacts): Lane | undefined {
  if (e.section === Section.Orchestration) return undefined;

  // a review environment is no workspace of the user's: it keeps its own group
  if (e.section === Section.Reviews) return Lane.Reviews;

  if (e.fault || e.error || e.blocked || e.unsaved) return Lane.NeedsYou;

  if (restsInLocalReview(e)) return Lane.LocalReview;

  if (wantsYou(e)) return Lane.NeedsYou;

  const lane = e.card ? LANE_OF_CARD[cardLane(e.card)] : Lane.Stopped;

  return e.section === Section.Watching && (lane === Lane.Working || lane === Lane.Stopped) ? Lane.Watching : lane;
}

/** `e` with the hourglass while its checks wait. */
export const withWaitingGlyph = (e: Entry): Entry => (laneOf(e) === Lane.Waiting ? { ...e, glyph: WAITING_GLYPH } : e);

/** Where a state sorts by status: the agents that want you first, then busy, then the rest. */
const statusRank = (e: Entry): number => {
  if (e.fault || e.error) return 0;

  if (wantsYou(e)) return 1;

  return e.state === "busy" ? 2 : 3;
};

/** A group view: the decorator whose groups head the Workspaces frame, and the order its config lists them in. */
export interface Grouping {
  id: string;
  listed: readonly string[];
}

/** `items` in the order `mode` gives: a built-in mode, or a decorator's sort values (none last), then the name. */
function orderBy(items: Entry[], mode: SidebarSort): Entry[] {
  if (isDecorSort(mode)) {
    const compare = compareByDecor(decorSortId(mode));

    return items.toSorted((a, b) => compare({ name: a.tab, decor: a.decor }, { name: b.tab, decor: b.decor }));
  }

  return sortBy(items, mode, (e) => ({ name: e.tab, rank: statusRank(e), since: e.since }));
}

/**
 * The orchestration tabs as they are, then the workspaces ordered by `mode`: a name, how much each needs you, how long it
 * has been in its state, or a decorator's sort. They sit in their lanes, or, with `grouping`, under that decorator's groups.
 */
export function sortEntries(list: Entry[], mode: SidebarSort, grouping?: Grouping): Entry[] {
  const pinned = list.filter((e) => e.section === Section.Orchestration);

  if (grouping) {
    const workspaces = list.flatMap((e) => (e.section === Section.Orchestration ? [] : [{ ...e, group: e.decor?.group[grouping.id] ?? NO_GROUP }]));
    const heads = groupOrder(grouping.listed, workspaces.map((e) => e.group));

    return [...pinned, ...heads.flatMap((g) => orderBy(workspaces.filter((e) => e.group === g), mode))];
  }

  return [...pinned, ...LANE_ORDER.flatMap((lane) => orderBy(list.filter((e) => laneOf(e) === lane), mode))];
}

/** The groups the focused view keeps: what wants you, what has stopped, and review environments. Working, checking, waiting and watching hide. */
const FOCUS_LANES: readonly Lane[] = [Lane.NeedsYou, Lane.LocalReview, Lane.Stopped, Lane.Reviews];

/** `list` without the workspaces that are working, tooling, checking, waiting or watching. Orchestration tabs and `keep` (the pane's own tab, so the list never loses its place) stay. */
export const focusEntries = (list: Entry[], keep?: string): Entry[] =>
  list.filter((e) => {
    const lane = laneOf(e);

    return lane === undefined || e.tab === keep || FOCUS_LANES.includes(lane);
  });

/** The list the sidebar draws, and how many workspaces the focused view left out of it. */
export interface Arranged {
  list: Entry[];
  hidden: number;
}

/** `list` in the order `mode` gives, under `grouping`'s groups when set, trimmed by `focusEntries` when `focused`; `hidden` is how many it left out. */
export function arrangeEntries(list: Entry[], mode: SidebarSort, focused: boolean, keep?: string, grouping?: Grouping): Arranged {
  const sorted = sortEntries(list, mode, grouping);
  const shown = focused ? focusEntries(sorted, keep) : sorted;

  return { list: shown, hidden: sorted.length - shown.length };
}

/** How many leading entries sit in the Orchestration frame, which never scrolls. */
export const pinnedCount = (list: Entry[]) => list.filter((e) => e.section === Section.Orchestration).length;

/** Rows the Orchestration frame takes: its two borders and its cards, or none when it is empty. */
export const pinnedRowsFor = (heights: number[], pinned: number) => (pinned ? 2 + heights.slice(0, pinned).reduce((n, h) => n + h, 0) : 0);

/**
 * Rows between the Workspaces frame's top border and its divider, for a pane `height` rows tall, after the
 * Orchestration frame, the footer rows (a prompt, a busy note or an error) under the divider and the rows of the help panel.
 */
export const bodyRowsFor = (height: number, pinnedRows = 0, footerRowCount = 0, helpRowCount = 0) =>
  Math.max(1, height - pinnedRows - CHROME_TOP - CHROME_BOTTOM - footerRowCount - helpRowCount);

/** The scroll offset closest to `offset` that shows entry `selected`, given each entry's row `heights`. */
export function scrollFor(selected: number, offset: number, heights: number[], rows: number): number {
  if (selected < offset) return selected;
  let start = offset;
  const span = () => heights.slice(start, selected + 1).reduce((n, h) => n + h, 0);

  while (start < selected && span() > rows) start++;

  return start;
}

/** Pull `offset` back so the list never leaves blank rows below it while earlier entries are hidden. */
export function clampScroll(offset: number, heights: number[], rows: number): number {
  let start = Math.max(0, Math.min(offset, heights.length - 1));
  const span = (from: number) => heights.slice(from).reduce((n, h) => n + h, 0);

  while (start > 0 && span(start - 1) <= rows) start--;

  return start;
}

/** Rows above the workspace list (top border) and below it (divider, two limit rows, bottom border). */
const CHROME_TOP = 1;
const CHROME_BOTTOM = 4;

/** Longest a title may wrap to. */
const MAX_TITLE_ROWS = 3;

/**
 * A status line: its words and their colour. `time` is the elapsed time, kept apart because it sits after the bar and before the words.
 * `bar` is the progress bar at the line's left; a bar cut short by fitting keeps its colours (`paintStatus` finds it by its glyphs).
 */
type StatusLine = { text: string; color: Color; time?: string; tint?: { text: string; color: Color }; bar?: BarCell[] };

/** The line as plain text: its time, then its words. */
const plainStatus = (s: StatusLine): string => [s.time, s.text].filter(Boolean).join(" ");

/** The agent half of a card's status line: what Claude is doing. */
const STATE_TEXT: Record<AgentState, StatusLine> = {
  waiting: { text: "needs input", color: "yellow" },
  empty: { text: "empty", color: "grey" },
  done: { text: "finished", color: "green" },
  bg: { text: "background tasks", color: "cyan" },
  busy: { text: "working", color: "blue" },
  idle: { text: "idle", color: "grey" },
  end: { text: "ended", color: "red" },
};

/** Shown for a workspace with no recorded agent state. */
const NO_SESSION_TEXT = { text: "no session", color: "grey" } as const satisfies { text: string; color: Color };

const BLOCK_TEXT: Record<RemovalBlock, StatusLine> = {
  [RemovalBlock.MergedUnsaved]: { text: "merged · unsaved work", color: "yellow" },
};

const UNSAVED_TEXT: StatusLine = { text: "ended · unsaved work", color: "red" };
const STALLED_TEXT = "stopped · work left";

/** The glyph of a stopped agent that stalled with work left. */
export const STALLED_GLYPH = ICON.Hand;

/** The glyph of a watched workspace whose agent is at rest. */
export const WATCHING_GLYPH = ICON.Watching;

/** `e` with its finish verdict and the glyph it gives: stalled, watched at rest, else the agent state's own. */
export function withFinish(e: Entry, finish: Finish | undefined): Entry {
  const judged = finish ? { ...e, finish } : e;

  // a watched workspace that stopped with work left is no longer just watching: it goes back with the rest
  if (e.section === Section.Watching && e.state === "done" && finish === Finish.Stalled) return { ...judged, section: Section.Workspaces, glyph: STALLED_GLYPH };

  if (e.section === Section.Watching && isResting(e.state)) return { ...judged, glyph: WATCHING_GLYPH };

  return e.state === "done" && finish === Finish.Stalled ? { ...judged, glyph: STALLED_GLYPH } : judged;
}

const ASLEEP_TEXT: StatusLine = { text: "asleep · machine busy", color: "yellow" };
const PRIORITY_STUCK_TEXT: StatusLine = { text: "priority raised · restart to apply", color: "yellow" };
const FAULT_COLOR: Color = "red";

const isAttention = (e: Entry): boolean => e.state !== undefined && ATTENTION.includes(e.state);

const isBusyOrAttention = (e: Entry): boolean => e.state === "busy" || isAttention(e);

/** The status line of an entry that is flagged: unreadable, cleanup failed, kept by the sweep, unsaved work, a local review, a cleanup or icebox suggestion, a raised class waiting on a restart. */
function flaggedStatus(e: Entry): StatusLine | undefined {
  if (e.fault) return { text: `error: ${e.fault}`, color: FAULT_COLOR };

  if (e.error) return { text: `cleanup failed: ${e.error}`, color: FAULT_COLOR };

  if (e.blocked) return BLOCK_TEXT[e.blocked];

  if (e.unsaved) return UNSAVED_TEXT;

  if (e.localReview && restsInLocalReview(e)) {
    return { text: `review: ${stripControl(e.localReview)}`, color: "purple" };
  }

  if (e.cleanup && !isBusyOrAttention(e)) return { text: `ready for cleanup: ${e.cleanup}`, color: "cyan" };

  if (e.idleHint && !isAttention(e)) return { text: e.idleHint, color: "cyan" };

  if (e.priorityStuck && !isBusyOrAttention(e)) return PRIORITY_STUCK_TEXT;

  return undefined;
}

/** An entry's status line, by priority: unreadable, cleanup failed, kept by the sweep, unsaved work, an icebox suggestion (unless the agent wants you), a raised class waiting on a restart (unless the agent is working or wants you), then `claude status - task status`. */
export function statusFor(e: Entry): StatusLine | undefined {
  const flagged = flaggedStatus(e);

  if (flagged) return flagged;

  if (e.asleep) return withTask(ASLEEP_TEXT, e);

  if (e.state === "done" && e.finish === Finish.Stalled) {
    return withTask({ text: STALLED_TEXT, color: "yellow" }, e);
  }

  if (e.card) return withTask(cardText(e.card, e), e);

  // an orchestration tab has no task, so no suffix
  const claude = e.state ? stateText(e) : e.task ? NO_SESSION_TEXT : undefined;

  if (!claude) return undefined;

  return withTask(claude, e);
}

/** The words of a card's status line: its headline, then its chips. A working card keeps what it is doing, and a card of an agent with a clock keeps the clock, which the card does not carry. */
function cardText({ headline, chips }: StateCard, e: Entry): StatusLine {
  const agent = e.state ? stateText(e) : undefined;
  const working = headline.key === "run.working" ? agent : undefined;
  const text = [working?.text ?? headline.text, ...chips.map((chip) => chip.text)].join(" · ");

  return { ...agent, text, color: working?.color ?? colorOf(headline) };
}

/** `line` as `bar time words task`, the bar hard left; a card with a task but no bar reads `time words - task`. */
function withTask(line: StatusLine, e: Entry): StatusLine {
  if (e.progress) {
    const bar = e.progress.bar;

    return { ...line, text: [barText(bar), line.time, line.text, e.task].filter(Boolean).join(" "), bar };
  }

  const text = plainStatus(line);

  return { ...line, text: e.task ? `${text} - ${e.task}` : text };
}

/** What a working card says it is doing: `goal:step:action`, the goal standing in for the stage's section while there is one. */
function busyText(e: Entry): string {
  const stage = e.progress ? sectionStep(e.progress) : undefined;
  const lead = e.goal ?? stage?.section ?? (e.tooling && !e.action ? "tooling" : "working");

  return [lead, stage?.step, e.action].filter(Boolean).join(":");
}

/** `4m12s` under ten minutes, then `12m`, then `1h05m`; `seconds: false` rounds down to whole minutes (under a minute stays in seconds). */
export function durationText(ms: number, { seconds = true } = {}): string {
  const secs = Math.max(0, Math.floor(ms / 1000));

  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);

  if (mins < 10) return seconds ? `${mins}m${String(secs % 60).padStart(2, "0")}s` : `${mins}m`;

  return mins < 60 ? `${mins}m` : `${Math.floor(mins / 60)}h${String(mins % 60).padStart(2, "0")}m`;
}

/** States whose elapsed time is worth showing. */
const TIMED: ReadonlySet<AgentState> = new Set<AgentState>(["busy", "waiting", "done", "bg"]);

const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;

/** The state's own words: a finished card's background tasks, a working card's activity, else the state's text. */
function stateHead(e: Entry, state: AgentState, baseText: string): string {
  if (state === "bg" && e.agents) return `finished · ${plural(e.agents, "task")} running`;

  return state === "busy" ? busyText(e) : baseText;
}

/** What follows the head: a waiting card's proposals or tool, a working card's sub-agents. */
function stateSuffix(e: Entry, state: AgentState): string {
  if (state === "busy") return e.agents ? ` · ${plural(e.agents, "agent")}` : "";

  if (state !== "waiting") return "";

  if (e.proposals) return ` · ${proposalsText(e.proposals)} · ${REVIEW_KEY} to review`;

  return e.tool ? ` · ${e.tool}` : "";
}

/** The elapsed time shown: from the first second while working, only from a minute on for a wait or a finish. */
const stateTime = (state: AgentState, ms: number | undefined): string =>
  ms !== undefined && TIMED.has(state) && (state === "busy" || ms >= 60_000) ? durationText(ms, { seconds: state === "busy" }) : "";

/** The state's status line with its detail. Time shows from the first second while working, but only from a minute on for a wait or a finish. */
export function stateText(e: Entry, now = Date.now()): StatusLine {
  const { state } = e;

  if (!state) return { text: "", color: "grey" };
  const base = STATE_TEXT[state];
  // a working card times the call that is running, else the turn
  const from = state === "busy" && e.actionSince !== undefined ? e.actionSince : e.since;
  const ms = from === undefined ? undefined : now - from;
  const time = stateTime(state, ms);
  const tint = ms === undefined ? undefined : timeTint(state, ms);
  const line: StatusLine = { text: `${stateHead(e, state, base.text)}${stateSuffix(e, state)}`, color: base.color };

  if (time) line.time = time;

  if (tint && tint !== base.color && time) line.tint = { text: time, color: tint };

  return line;
}

/** The Workspaces frame title: with how many agents want you (`ATTENTION` states) once any do, the sort, a decorator's group view and the focused view. */
export function workspacesTitle(list: Entry[], mode?: SidebarSort, hidden?: number, grouping?: string): string {
  const n = list.filter((e) => e.section !== Section.Orchestration && wantsYou(e)).length;
  const base = n ? `Workspaces · ${n} need you` : "Workspaces";
  const sorted = mode ? `${base} · ${sidebarSortLabel(mode)}` : base;
  const grouped = grouping ? `${sorted} · ${grouping} groups` : sorted;

  return hidden === undefined ? grouped : `${grouped} · focus, ${hidden} hidden`;
}

/** `text` broken at spaces into lines of at most `width` columns; an over-long word is split. */
export function wrapText(text: string, width: number): string[] {
  const lines: string[] = [];
  let line = "";
  const push = () => { if (line) lines.push(line); line = ""; };

  for (const word of text.split(/\s+/).filter(Boolean)) {
    let rest = word;

    while (textWidth(rest) > width) {
      push();
      let head = "";

      for (const ch of rest) {
        if (textWidth(head + ch) > width) break;
        head += ch;
      }

      if (!head) break;
      lines.push(head);
      rest = rest.slice(head.length);
    }

    if (!rest) continue;

    if (!line) line = rest;
    else if (textWidth(line) + 1 + textWidth(rest) <= width) line += ` ${rest}`;
    else { push(); line = rest; }
  }

  push();

  return lines.length ? lines : [""];
}

/** What starts a card's first row: a workspace's digit hint and agent glyph; an orchestration card shows neither. */
const leadOf = (e: Entry, workspaceIndex: number): string =>
  e.section === Section.Orchestration ? "" : `${workspaceIndex < 9 ? `⌥${workspaceIndex + 1}` : String(workspaceIndex + 1).padStart(2)} ${e.glyph} `;

/**
 * The unstyled title rows of an entry: a workspace's digit hint and glyph lead the first, the rest are indented under the text.
 * `workspaceIndex` is the entry's place among the workspaces, negative for an orchestration card, which shows neither.
 */
function titleRows(e: Entry, workspaceIndex: number, inner: number, maxRows = MAX_TITLE_ROWS): string[] {
  const lead = leadOf(e, workspaceIndex);
  const lines = wrapText(e.label, Math.max(1, inner - textWidth(lead)));
  const clipped = lines.length > maxRows ? [...lines.slice(0, maxRows - 1), `${lines.slice(maxRows - 1).join(" ")}`] : lines;

  return clipped.map((l, i) => (i === 0 ? lead : " ".repeat(textWidth(lead))) + l);
}

/** The expanded card never clips its title. */
const EXPANDED_TITLE_ROWS = Number.POSITIVE_INFINITY;

/** Whether `e` is drawn as a compact card under `view`: only in the Workspaces frame; orchestration cards are always one line already. */
const drawsCompactRow = (e: Entry, view: CardView): boolean => Boolean(view.compact) && e.section !== Section.Orchestration;

/** Screen rows one entry takes: its wrapped title, a status line, its stack lines and receipt; a compact card is one row. */
export const entryHeight = (e: Entry, workspaceIndex: number, inner: number, view: CardView = {}) => {
  if (isOneLine(e)) return 1;

  if (isExpanded(e, view)) return expandedLines(e, workspaceIndex, false, inner, view).length;

  if (drawsCompactRow(e, view)) {
    return 1;
  }

  return titleRows(e, workspaceIndex, inner).length + 1 + (e.stacks?.length ?? 0) + (e.receipt ? 1 : 0);
};

/** The entry fields that decide a lane. */
type LaneFacts = Pick<Entry, "state" | "finish" | "section" | "fault" | "error" | "blocked" | "unsaved" | "checks" | "card">;

/** What heads entry `e`: its decorator group while the sidebar groups by one, else its lane; an orchestration tab has none. */
const headingOf = (e: LaneFacts & Pick<Entry, "group">): string | undefined =>
  e.section === Section.Orchestration ? undefined : e.group !== undefined ? `group:${e.group}` : laneOf(e);

/** Whether entry `i` is the first of its lane (or decorator group), which the header row sits above. */
export const startsLane = (list: readonly (LaneFacts & Pick<Entry, "group">)[], i: number): boolean => {
  const heading = headingOf(list[i]!);

  return heading !== undefined && (i === 0 || headingOf(list[i - 1]!) !== heading);
};

/** The header row above the first workspace of `lane`. */
const groupHeader = (glyph: string, name: string, inner: number): string => {
  const head = `── ${glyph} ${name[0]!.toUpperCase()}${name.slice(1)} `;

  return dim(fit(head + "─".repeat(Math.max(0, inner - textWidth(head))), inner));
};

const laneHeader = (lane: Lane, inner: number): string => groupHeader(LANE_GLYPH[lane], lane, inner);

/** The glyph of a decorator group's header. */
const DECOR_GROUP_GLYPH = "▸";

/** The header row above the first card of `e`'s heading: its decorator group, else its lane. */
export const headerFor = (e: Entry, inner: number): string => (e.group !== undefined ? groupHeader(DECOR_GROUP_GLYPH, e.group, inner) : laneHeader(laneOf(e)!, inner));

const FINISHED_TITLE = "recently finished";

const FINISHED_GLYPH = "✓";

const FINISHED_LABEL_MIN = 10;

export function finishedText(r: Pick<CleanupRecord, "cause" | "stage" | "pr">): string {
  const as = finishedAs(r);
  const stage = lastStage(r);

  if (as === FinishedAs.Unknown) {
    return `removed · ${r.cause}`;
  }

  return as === FinishedAs.Merged || stage === undefined ? as : `${as} · ${STAGE_LABEL[stage]}`;
}

export function finishedRow(r: CleanupRecord, inner: number, now: number): string {
  const name = stripControl(r.label || r.ws);
  const tail = ` ${finishedText(r)} · ${durationText(Math.max(0, now - r.atMs), { seconds: false })}`;
  const room = Math.max(Math.min(FINISHED_LABEL_MIN, textWidth(name)), inner - textWidth(tail));

  return dim(fit(fit(name, room) + tail, inner));
}

export function finishedRows(finished: readonly CleanupRecord[], inner: number, now: number, spare: number): string[] {
  if (finished.length === 0 || spare < 2) {
    return [];
  }

  return [groupHeader(FINISHED_GLYPH, FINISHED_TITLE, inner), ...finished.map((r) => finishedRow(r, inner, now))].slice(0, spare);
}

/** Row heights for the whole list in a pane `width` columns wide; the first entry of each lane carries its header. */
export const entryHeights = (list: Entry[], width: number, view: CardView = {}) => {
  const pinned = pinnedCount(list);

  return list.map((e, i) => entryHeight(e, i - pinned, Math.max(1, width - 4), view) + (startsLane(list, i) ? 1 : 0));
};

/** The expanded card: the whole title, the state, the PR and CI rows and the last tool calls. */
function expandedLines(e: Entry, workspaceIndex: number, selected: boolean, inner: number, view: CardView): string[] {
  const { toolCalls = [], now = 0 } = view.expanded ?? {};
  const indent = statusIndent(e);
  const status = statusFor(e);
  const titles = titleRows(e, workspaceIndex, inner, EXPANDED_TITLE_ROWS).map((r) => fit(r, inner));
  const row = status || e.decor?.badges.length ? decoratedStatus(e, indent, status, undefined, inner) : undefined;
  const details = detailRows(e, toolCalls, now).map((r) => fit(`${" ".repeat(textWidth(indent))}${r}`, inner));

  if (selected) return [...titles, ...(row ? [row.plain] : []), ...details].map(inverse);

  return [...titles, ...(row ? [row.painted] : []), ...details];
}

/** What leads a status row: the priority icon under the agent glyph, else blanks as wide as the title's lead. */
function statusIndent(e: Pick<Entry, "glyph" | "priorityIcon">): string {
  const width = 3 + textWidth(e.glyph) + 1;

  if (!e.priorityIcon) {
    return " ".repeat(width);
  }

  const lead = `   ${stripControl(e.priorityIcon)}`;

  return lead + " ".repeat(Math.max(1, width - textWidth(lead)));
}

/** Narrowest text a status row keeps when a gauge shares it. */
const MIN_STATUS_COLS = 8;

/** The gauge to show on `e`'s status line: only while the agent works and no fault, cleanup, sweep, unsaved or icebox note has the line (see `statusFor`). */
const gaugeFor = (e: Entry): string | undefined =>
  e.gauge && e.state === "busy" && !(e.fault || e.error || e.blocked || e.unsaved || e.idleHint) ? gaugeText(e.gauge) : undefined;

/** What shares the right edge of the status row: the gauge while working, else the PR chips when the bar does not already show the one PR. */
const edgeFor = (e: Entry): string | undefined => gaugeFor(e) ?? (e.progress && (e.prs?.length ?? 0) <= 1 ? undefined : prChips(e));

/** The status row: the text fitted to `inner`, or, with a gauge, to what is left of it so the gauge stays at the right edge. */
const statusRow = (text: string, gauge: string | undefined, inner: number): string =>
  gauge && inner > textWidth(gauge) + MIN_STATUS_COLS ? `${fit(text, inner - textWidth(gauge) - 1)} ${gauge}` : fit(text, inner);

/** A status row with decorator badges after its text, in parts: the status text, the badges, the padding, then the edge. */
export interface BadgedRow {
  status: string;
  badges: DecorBadge[];
  pad: string;
  edge: string;
}

/**
 * `text` (the indent and the status text) and `badges` fitted to `inner` columns, the edge (gauge or PR chips) at the right
 * as `statusRow` places it. The badges follow the text; a short row cuts them first, down to `MIN_BADGE_COLS`, then the text
 * (`fitWithBadges`).
 */
export function badgedRow(text: string, badges: readonly DecorBadge[], edge: string | undefined, inner: number): BadgedRow {
  const edgeCols = edge && inner > textWidth(edge) + MIN_STATUS_COLS ? textWidth(edge) + 1 : 0;
  const fitted = fitWithBadges(text, badges, Math.max(0, inner - edgeCols));

  return { status: fitted.text, badges: fitted.badges, pad: fitted.pad, edge: edgeCols ? ` ${edge}` : "" };
}

/** A card's status row, plain for the selected (inverse) card and painted for the others. */
interface StatusRows {
  plain: string;
  painted: string;
}

/** `e`'s status row: with its decorator badges after the text (`badgedRow`) when it has any, else the text and the edge (`statusRow`). */
function decoratedStatus(e: Entry, indent: string, status: StatusLine | undefined, edge: string | undefined, inner: number): StatusRows {
  const text = `${indent}${status?.text ?? ""}`;
  const badges = e.decor?.badges ?? [];

  if (badges.length) {
    const r = badgedRow(text, badges, edge, inner);

    return { plain: badgedPlain(r), painted: badgedPainted(r, status) };
  }

  const plain = statusRow(text, edge, inner);

  return { plain, painted: status ? paintStatus(plain, status) : plain };
}

/** A badged row as plain text, for the selected (inverse) card. */
export const badgedPlain = (r: BadgedRow): string => `${r.status}${r.badges.length ? ` ${r.badges.map((b) => b.text).join(" ")}` : ""}${r.pad}${r.edge}`;

/** A badged row painted: the status text and edge as `paintStatus` colours them, each badge in its own colour. */
function badgedPainted(r: BadgedRow, status: StatusLine | undefined): string {
  const paint = (t: string) => (status ? paintStatus(t, status) : t);
  const badges = r.badges.map((b) => (b.color ? colorize(b.text, b.color) : b.text)).join(" ");

  return `${paint(r.status)}${r.badges.length ? ` ${badges}` : ""}${r.pad}${r.edge ? paint(r.edge) : ""}`;
}

/** `line` in the status colour, with the elapsed time in its own tint and each bar cell in its own colour, where they are still on the line after fitting. */
function paintStatus(line: string, status: StatusLine): string {
  const chars = [...line];
  const { tint, bar } = status;

  // positions count code points, as `chars` does
  const startOf = (part: string | undefined): number => {
    const at = part ? line.indexOf(part) : -1;

    return at < 0 ? -1 : line.slice(0, at).length;
  };

  const tintFrom = startOf(tint?.text);
  // the bar leads the text, after the row's indent; fitting may have cut it, so look for the longest part of it still on the line
  const glyphs = bar ? [...barText(bar)] : [];
  const barFrom = glyphs.map((_, i) => startOf(glyphs.slice(0, glyphs.length - i).join(""))).find((at) => at >= 0) ?? -1;

  const colorAt = (i: number): Color => {
    // fitting can cut the bar short, so a cell is coloured only while its glyph is still on the line
    const cell = bar && barFrom >= 0 && i >= barFrom ? bar[i - barFrom] : undefined;

    if (cell && chars[i] === cell.glyph) {
      return cell.color;
    }

    return tint && tintFrom >= 0 && i >= tintFrom && i < tintFrom + [...tint.text].length ? tint.color : status.color;
  };

  const colors = chars.map((_, i) => colorAt(i));
  const starts = colors.flatMap((c, i) => (i === 0 || c !== colors[i - 1] ? [i] : []));

  return starts.map((s, k) => colorize(chars.slice(s, starts[k + 1]).join(""), colors[s]!)).join("");
}

/** Widest PR chip: three icons and a `+N`. */
const CHIP_COLS = 7;

/** The claimed PRs as health icons, worst first, for the right edge of the status row: the same icons the PR tabs show. A conflict pulses once `animate` has stamped the card. */
function prChips(e: Entry): string | undefined {
  const inputs = (e.prs ?? []).flatMap((p) => prHealthInput(p.status) ?? []);

  if (!inputs.length || e.badge) return undefined;

  return badgeText(badgeOf(inputs), CHIP_COLS, e.at, e.at !== undefined);
}

/** A card has a problem when its status line is an error, a failed cleanup, a kept merge or unsaved work. */
const hasProblem = (e: Entry): boolean => Boolean(e.fault || e.error || e.blocked || e.unsaved);

/** The title rows painted by the card's tone: bold yellow waiting for you, green done, red problem, dim when idle. */
function toneRows(rows: string[], e: Entry): string[] {
  const tone = titleTone(e.state, Boolean(e.task), hasProblem(e));

  if (tone === undefined) return rows;

  if (tone === "dim") return rows.map(dim);
  const paint = e.state === "waiting" ? (r: string) => bold(colorize(r, tone)) : (r: string) => colorize(r, tone);

  return rows.map(paint);
}

/**
 * The one row of a compact card, `inner` columns wide: digit, glyph, the item id (the label when it has none) in the
 * card's title tone, then the progress bar in its cell colours when it fits.
 */
function compactRow(e: Entry, index: number, selected: boolean, inner: number): string {
  const head = `${leadOf(e, index)}${e.itemId ?? e.label}`;
  const cells = e.progress ? e.progress.bar : [];
  const glyphs = barText(cells);
  const used = textWidth(head) + 1 + textWidth(glyphs);

  if (cells.length === 0 || used > inner) {
    const row = selected ? inverse(fit(head, inner)) : toneRows([fit(head, inner)], e)[0]!;

    return e.stale && !selected ? dim(row) : row;
  }

  if (selected) {
    return inverse(fit(`${head} ${glyphs}`, inner));
  }

  const row = `${toneRows([head], e)[0]!} ${cells.map((c) => colorize(c.glyph, c.color)).join("")}${" ".repeat(inner - used)}`;

  return e.stale ? dim(row) : row;
}

/** Every orchestration tab is one row, with or without a pane, in fault state or not: its status is inline. */
const isOneLine = (e: Entry): boolean => e.section === Section.Orchestration;

/** The Orchestrator's card: the orchestration tab with an agent and no pane. */
const isOrchestrator = (e: Entry): boolean => isOneLine(e) && orchestrationTab(e.tab)?.pane === undefined;

/** Columns of an inline fault's short text; the full text goes to the footer for the selected card. */
const FAULT_SHORT_COLS = 24;

/** Columns a tab badge may take inline. */
const BADGE_INLINE_COLS = 12;

/** Narrowest cut of a segment worth showing; a first segment with less room than this is dropped whole. */
const MIN_CUT_COLS = 4;

/** Joins the inline status segments. */
const SEGMENT_GAP = " · ";

interface Segment {
  text: string;
  color: Color;
}

/** The first line of a fault, cut to `FAULT_SHORT_COLS`. */
const shortFault = (fault: string): string => fit(`✗ ${fault.split("\n")[0]!.trim()}`, FAULT_SHORT_COLS).trimEnd();

/** The counters of the Orchestrator's card: `2 watching · 3 need you (2 plan, 1 CI)`; undefined when both are zero. */
const countsText = (c: NonNullable<Entry["counts"]>): string | undefined => {
  const kinds = c.kinds.map(([kind, n]) => `${n} ${kind}`).join(", ");
  const parts = [c.watching ? `${c.watching} watching` : "", c.needsYou ? `${c.needsYou} need you (${kinds})` : ""].filter(Boolean);

  return parts.length ? parts.join(SEGMENT_GAP) : undefined;
};

/**
 * An orchestration card's inline status, highest priority first: the fault, the agent's state with its elapsed time,
 * the tab's badge, the counters, the last turn. A fault replaces the rest, which a broken card cannot vouch for.
 */
function inlineSegments(e: Entry): Segment[] {
  if (e.fault) return [{ text: shortFault(e.fault), color: FAULT_COLOR }];

  const status = e.state ? stateText(e) : undefined;
  const counts = e.counts ? countsText(e.counts) : undefined;

  const segments: (Segment | undefined)[] = [
    status && plainStatus(status) ? { text: plainStatus(status), color: status.color } : undefined,
    e.badge ? { text: badgeText(e.badge, BADGE_INLINE_COLS), color: badgeColor(e.badge) } : undefined,
    counts ? { text: counts, color: "cyan" } : undefined,
    e.receipt && e.state !== "busy" ? { text: receiptText(e.receipt), color: "grey" } : undefined,
  ];

  return segments.filter((s) => s !== undefined);
}

/** The segments that fit `room` columns, in priority order; one that does not fit is skipped. Only the first is ever cut to fit, and only when at least `MIN_CUT_COLS` remain. */
function fitSegments(segments: Segment[], room: number): Segment[] {
  const kept: Segment[] = [];
  let used = 0;

  for (const s of segments) {
    const gap = kept.length ? textWidth(SEGMENT_GAP) : 0;

    if (used + gap + textWidth(s.text) <= room) {
      kept.push(s);
      used += gap + textWidth(s.text);
      continue;
    }

    if (kept.length === 0 && room >= MIN_CUT_COLS) {
      kept.push({ ...s, text: fit(s.text, room).trimEnd() });
      break;
    }
  }

  return kept;
}

/** The one row of an orchestration card: the name, then its inline status in the state's colours. */
function oneLine(e: Entry, selected: boolean, inner: number): string {
  const name = fit(e.label, inner).trimEnd();
  const head = `${name}  `;
  const room = inner - textWidth(head);
  const kept = room > 0 && textWidth(e.label) < inner ? fitSegments(inlineSegments(e), room) : [];

  if (selected) {
    return inverse(fit(kept.length ? `${head}${kept.map((s) => s.text).join(SEGMENT_GAP)}` : name, inner));
  }

  if (!kept.length) {
    return fit(name, inner);
  }

  const detail = kept.map((s) => colorize(s.text, s.color)).join(SEGMENT_GAP);
  const pad = " ".repeat(Math.max(0, room - textWidth(kept.map((s) => s.text).join(SEGMENT_GAP))));

  return `${head}${detail}${pad}`;
}

/** The rows of one entry, each `inner` columns wide: the current one inverse, others with a coloured status line; `view` can make it compact or the expanded card. */
export function entryLines(e: Entry, workspaceIndex: number, selected: boolean, inner: number, view: CardView = {}): string[] {
  if (isOneLine(e)) {
    return [oneLine(e, selected, inner)];
  }

  if (isExpanded(e, view)) return expandedLines(e, workspaceIndex, selected, inner, view);

  if (drawsCompactRow(e, view)) {
    return [compactRow(e, workspaceIndex, selected, inner)];
  }

  const titles = titleRows(e, workspaceIndex, inner).map((l) => fit(l, inner));
  const indent = statusIndent(e);
  const status = e.badge ? { text: badgeText(e.badge, Math.max(1, inner - textWidth(indent))), color: badgeColor(e.badge) } : statusFor(e);
  const row = decoratedStatus(e, indent, status, edgeFor(e), inner);
  const sub = row.plain;
  const pad = " ".repeat(textWidth(indent));
  const stacks = (e.stacks ?? []).map((st) => fit(`${pad}${stackText(st)}`, inner));
  const receipt = e.receipt ? [fit(`${pad}${receiptText(e.receipt)}`, inner)] : [];
  const subRow = [row.painted];

  if (selected) return [...titles, sub, ...stacks, ...receipt].map(inverse);
  const lines = [...toneRows(titles, e), ...subRow, ...stacks.map(dim), ...receipt.map(dim)];

  return e.stale ? lines.map(dim) : lines;
}

/** Whether this sidebar should bring its Claude pane back: the workspace is live, the user did not end the session, and its tab is the one in view (opening a pane focuses it). */
export const shouldKeepAgent = (w: WorkspaceState | undefined, endedForGood: boolean, focused: boolean): boolean =>
  w !== undefined && !w.removing && !isIceboxed(w) && !endedForGood && focused;

/** What the sidebar reads on every poll. Injectable so a throwing reader can be tested without tmux, git or files. */
export interface SidebarReaders {
  tabOrder: () => string[];
  /** Reopen a closed orchestration tab (a no-op under a user layout). */
  keepOrchestration: (order: string[]) => void;
  /** Reopen this tab's Claude pane when it was closed; absent for an orchestration tab, which has its own keeper. */
  keepAgent?: (state: State) => void;
  /** Start the merged-PR sweep when this sidebar's turn comes. */
  sweep: () => void;
  /** Start the watch tick when this sidebar's turn comes (`watchTurn`). */
  watch?: (state: State) => void;
  /** Judge the workspaces whose agent stopped: finished, or stalled with work left (`createFinisher`). */
  finish?: (stopped: readonly string[]) => ReadonlyMap<string, Finish>;
  readState: (fallback: State) => { state: State; fault?: string };
  /** The check queue, read once per poll for the cards' checking and waiting lanes. */
  queue: () => QueueView;
  entries: (order: string[], state: State, queue: QueueView | undefined) => Entry[];
  reap: (list: Entry[]) => ReapResult;
  limits: () => Limits | undefined;
  workingHours?: () => WorkingHours | undefined;
  /** A hint that new internal errors appeared (`src/error-hint.ts`); shown in the footer when nothing is faulted. */
  errors?: () => string | undefined;
  /**
   * The cards with what the root config's decorators say about them (`decorateReader`), and the first decorator's error.
   * Absent, or returning undefined, leaves the cards as they are: with no decorators nothing is read or run.
   */
  decorate?: (list: Entry[], state: State) => Decorated | undefined;
  /** The state cards by workspace, from the server's `sidebar` view; absent leaves the cards as they are. */
  cards?: () => ReadonlyMap<string, StateCard>;
}

/** The cards with their decor, and a failed decorator's one-line error for the footer. */
export interface Decorated {
  list: Entry[];
  error?: string;
}

/** One poll's result. The last good one is kept, so a poll that fails keeps the list on screen. */
export interface Model {
  list: Entry[];
  limits: Limits | undefined;
  workingHours?: WorkingHours | undefined;
  /** The last state that parsed. */
  state: State;
  finished?: readonly CleanupRecord[];
  /** The first thing that failed this poll, shown in the footer until a poll succeeds. */
  fault?: string;
  /** New internal errors since the Stats errors view was last shown; the footer's last resort. */
  errorHint?: string;
  /** A decorator whose last run failed, `decorator <id>: <why>`; shown in the footer when nothing else is. */
  decorError?: string;
}

export const EMPTY_MODEL: Model = { list: [], limits: undefined, state: { version: 1, workspaces: {} } };

const NO_REAP: ReapResult = { unsaved: new Set(), faults: new Map() };

/** The tabs of the workspaces that have stopped, which the finish verdicts are read for. */
const stoppedTabs = (list: Entry[]): string[] => list.flatMap((e) => (e.section !== Section.Orchestration && e.state === "done" && !e.fault ? [e.tab] : []));

/** `raw` with the card the server sent and what comes of it: the bar, the task text and the finish verdict. Records the stage the bar is at. */
function withCardFacts(raw: Entry, card: StateCard | undefined, finish: Finish | undefined): Entry {
  const progress = card && !raw.fault ? progressOfCard(card) : undefined;

  if (progress) stageTracker.note(raw.tab, progress);
  const e: Entry = { ...raw };

  if (card) e.card = card;

  if (progress) e.progress = progress;
  const task = raw.task ?? ([progress?.text, raw.localNote].filter(Boolean).join(" · ") || undefined);

  if (task) e.task = task;

  return withFinish(e, finish);
}

/**
 * One poll. Each reader runs on its own: the first failure becomes `fault`, and its part keeps `last`'s value or an
 * empty one. State is read first, so a bad state file is reported as itself, not as whatever reader hit it next; the
 * merge sweep, which would only hit it again, waits for the file to be readable.
 */
export function gather(readers: SidebarReaders, last: Model): Model {
  const faults: string[] = [];

  const attempt = <T>(what: string, fn: () => T, fallback: T): T => {
    try {
      return fn();
    } catch (e) {
      faults.push(`${what}: ${errorMessage(e)}`);
      reportError("sidebar", e, { what });

      return fallback;
    }
  };

  const read = attempt("state", () => readers.readState(last.state), { state: last.state });

  if (read.fault) {
    faults.push(read.fault);
  }

  const stateUnreadable = faults.length > 0;
  const state = stateUnreadable ? last.state : read.state;
  const order = attempt("tabs", readers.tabOrder, []);
  attempt("orchestration tabs", () => readers.keepOrchestration(order), undefined);

  if (!stateUnreadable) {
    attempt("agent pane", () => readers.keepAgent?.(state), undefined);
  }

  if (!stateUnreadable) {
    attempt("merge sweep", readers.sweep, undefined);
    attempt("watch", () => readers.watch?.(state), undefined);
  }

  const listed = attempt("workspace list", () => readers.entries(order, state, attempt<QueueView | undefined>("check queue", readers.queue, undefined)), last.list);
  const reaped = attempt("auto-remove", () => readers.reap(listed), NO_REAP);

  const finished = attempt("finish", () => readers.finish?.(stoppedTabs(listed)) ?? new Map<string, Finish>(), new Map<string, Finish>());

  const cards = attempt("state cards", () => readers.cards?.() ?? new Map<string, StateCard>(), new Map<string, StateCard>());

  const list = listed.map((raw) => {
    const e = withCardFacts(raw, cards.get(raw.tab), finished.get(raw.tab));
    const fault = reaped.faults.get(e.tab);

    // the hourglass goes on last: a card the reaper moved to Needs you keeps its own glyph
    return withWaitingGlyph(fault ? { ...e, fault } : reaped.unsaved.has(e.tab) ? { ...e, unsaved: true } : e);
  });

  const decorated = attempt("decorators", () => readers.decorate?.(list, state), undefined);
  const limits = attempt("limits", readers.limits, undefined);
  const workingHours = attempt("working hours", () => readers.workingHours?.(), undefined);

  const finishedRecords = attempt("recently finished", () => recentlyFinished(state.cleanups ?? [], new Set(Object.keys(state.workspaces))), last.finished ?? []);
  const model: Model = { list: withCounts(decorated?.list ?? list), limits, workingHours, state, finished: finishedRecords };

  if (decorated?.error) model.decorError = decorated.error;

  if (faults[0]) model.fault = faults[0];

  const errorHint = readers.errors ? attempt("errors", readers.errors, undefined) : undefined;

  if (errorHint) model.errorHint = errorHint;

  return model;
}

/** What `renderSidebar` draws beyond the list and the current card: the viewport, and the pieces set into the frame. */
interface SidebarFrame {
  /** How far the workspaces are scrolled: an index into them. */
  offset: number;
  height: number;
  width: number;
  limits: Limits | undefined;
  now?: number;
  version?: string;
  footer?: Footer;
  /** Compact cards and the one expanded card. */
  view?: CardView;
  /** The open help panel's rows, which sit above the bottom border. */
  help?: string[];
  workingHours?: WorkingHours | undefined;
  finished?: readonly CleanupRecord[];
}

/**
 * The whole sidebar as `height` rows of `width` columns. A rounded frame titled "Orchestration" holds a card per
 * orchestration tab; below it a frame titled "Workspaces" holds a card per workspace (title wraps), scrolled by
 * `offset` (an index into the workspaces), then a divider, the usage limits and any `footer` row,
 * with the `? keys` hint and `version` set into the bottom border. `current` indexes the whole list. `help` is the open help panel's rows, which sit above it. `view` picks compact cards and the one
 * expanded card.
 */
export function renderSidebar(list: Entry[], current: number, frameOptions: SidebarFrame): string[] {
  const { offset, height, width, limits, now = Date.now(), version = "", footer = IDLE_FOOTER, view = {}, help = [], workingHours, finished = [] } = frameOptions;
  const inner = Math.max(0, width - 4);
  const footerLines = footerRows(footer, inner);
  const pinned = pinnedCount(list);

  const cards = (from: number, to: number) =>
    list.slice(from, to).flatMap((e, i) => [...(startsLane(list, from + i) ? [headerFor(e, inner)] : []), ...entryLines(e, from + i - pinned, from + i === current, inner, view)]);

  const pinnedFrame = pinned ? [boxTop("Orchestration", width), ...cards(0, pinned).map(boxRow), boxBottom(width)] : [];
  const bodyRows = Math.max(0, height - pinnedFrame.length - CHROME_TOP - CHROME_BOTTOM - footerLines.length - help.length);
  const visible = cards(pinned + offset, list.length).slice(0, bodyRows);
  const tail = finishedRows(finished, inner, now, bodyRows - visible.length);
  const body = [...visible, ...tail, ...Array<string>(Math.max(0, bodyRows - visible.length - tail.length)).fill(" ".repeat(inner))];

  return [
    ...pinnedFrame,
    boxTop(workspacesTitle(list, view.sort, view.hidden, view.grouping), width),
    ...body.slice(0, bodyRows).map(boxRow),
    boxDivider(width),
    ...limitRows(limits, inner, now, workingHours).map(boxRow),
    ...footerLines.map(boxRow),
    ...help,
    boxBottom(width, borderLabel(version), "grey"),
  ];
}

/** What the row under the limits shows; idle shows no row. */
export const FooterKind = { Idle: "idle", Prompt: "prompt", Busy: "busy", Error: "error", Note: "note" } as const;

export type FooterKind = (typeof FooterKind)[keyof typeof FooterKind];

/** What a busy footer says is running. */
export const BusyVerb = { Starting: "starting", Freezing: "freezing", Running: "running" } as const;

export type BusyVerb = (typeof BusyVerb)[keyof typeof BusyVerb];

export type Footer =
  | { kind: typeof FooterKind.Idle }
  | { kind: typeof FooterKind.Prompt; prompt: Prompt }
  | { kind: typeof FooterKind.Busy; id: string; verb?: BusyVerb }
  | { kind: typeof FooterKind.Error; message: string }
  /** What a key binding did, such as `note: done`. */
  | { kind: typeof FooterKind.Note; message: string };

/** A footer that shows a row: a prompt, a busy note or an error. */
export type ActiveFooter = Exclude<Footer, { kind: typeof FooterKind.Idle }>;

export type PromptFooter = Extract<Footer, { kind: typeof FooterKind.Prompt }>;

export const IDLE_FOOTER: Footer = { kind: FooterKind.Idle };

/** What a card's headline asks of you, in a word, for the Orchestrator's per-kind counters. */
const ASK_OF_HEADLINE = new Map<string, string>([
  ["pending.permission", "permission"],
  ["pending.question", "question"],
  ["pending.plan", "plan"],
  ["pending.request", "request"],
  ["pending.comments", "comments"],
  ["pending.review", "review"],
  ["pending.stuck", "stuck"],
  ["failure.unsaved", "unsaved"],
  ["failure.conflict", "conflict"],
  ["failure.ci", "CI"],
  ["failure.changes", "changes"],
]);

/** Each kind of ask among the workspaces that want you, with how many, most first; a workspace whose card asks nothing (a stalled agent, a fault) counts as `stalled`. */
function askKinds(wanting: Entry[]): [string, number][] {
  const counts = new Map<string, number>();

  for (const e of wanting) {
    const kind = (e.card && ASK_OF_HEADLINE.get(e.card.headline.key)) || "stalled";

    counts.set(kind, (counts.get(kind) ?? 0) + 1);
  }

  return [...counts].sort((a, b) => b[1] - a[1]);
}

/** The Orchestrator's card with its watched and needs-you counts, which the other orchestration cards do not show. */
export function withCounts(list: Entry[]): Entry[] {
  const watching = list.filter((e) => e.section === Section.Watching).length;
  const wanting = list.filter((e) => e.section !== Section.Orchestration && wantsYou(e));
  const counts = { watching, needsYou: wanting.length, kinds: askKinds(wanting) };

  return list.map((e) => (isOrchestrator(e) ? { ...e, counts } : e));
}

/**
 * The footer to draw: the user's prompt or message first, else the last key press's fault, else this poll's, else the
 * selected orchestration card's own fault (its row shows only a short form), else none.
 */
export function footerToDraw(footer: Footer, inputFault: string | undefined, pollFault: string | undefined, selectedFault?: string): Footer {
  const fault = inputFault ?? pollFault ?? selectedFault;

  return footer.kind === FooterKind.Idle && fault ? { kind: FooterKind.Error, message: fault } : footer;
}

export const EMPTY_PROMPT: PromptFooter = { kind: FooterKind.Prompt, prompt: { text: "" } };

const promptLabel = (p: Prompt) => (p.binding !== undefined ? `${p.label ?? p.binding}: ` : p.id === undefined ? "new ws: " : `repo for ${p.id}: `);

/** The footer's rows: none when idle, else its one row. */
export const footerRows = (footer: Footer, inner: number): string[] => (footer.kind === FooterKind.Idle ? [] : [footerRow(footer, inner)]);

/** A footer that is not idle as one row `inner` columns wide. */
export function footerRow(footer: ActiveFooter, inner: number): string {
  switch (footer.kind) {
    case FooterKind.Prompt:
    {
      const typed = promptLine(promptLabel(footer.prompt), footer.prompt);

      return promptWithHint(typed, inner) ?? fitTail(typed, inner);
    }

    case FooterKind.Busy:
      return dim(fit(`${footer.verb ?? BusyVerb.Starting} ${footer.id}…`, inner));
    case FooterKind.Error:
      return colorize(fit(footer.message, inner), "red");
    case FooterKind.Note:
      return dim(fit(footer.message, inner));
  }
}

export const StartPlanKind = { Run: "run", AskRepo: "ask-repo", Invalid: "invalid" } as const;

export type StartPlanKind = (typeof StartPlanKind)[keyof typeof StartPlanKind];

export type StartPlan =
  | { kind: typeof StartPlanKind.Run; repo: string; id: string }
  | { kind: typeof StartPlanKind.AskRepo; id: string }
  | { kind: typeof StartPlanKind.Invalid; message: string };

/**
 * What a submitted prompt asks for. `<repo> <id>` runs as typed. An id alone uses the one repo the
 * workspace holds (`holds`); with none or several it asks for the repo, keeping the id.
 */
export function parseStart(p: Prompt, holds: readonly string[]): StartPlan {
  const words = p.text.trim().split(/\s+/).filter(Boolean);

  if (p.id !== undefined) {
    return words.length === 1
      ? { kind: StartPlanKind.Run, repo: words[0]!, id: p.id }
      : { kind: StartPlanKind.Invalid, message: `type one repo name for ${p.id}, such as ${holds[0] ?? "my-repo"}` };
  }

  if (words.length === 2) {
    return { kind: StartPlanKind.Run, repo: words[0]!, id: words[1]! };
  }

  if (words.length === 1) {
    return holds.length === 1 ? { kind: StartPlanKind.Run, repo: holds[0]!, id: words[0]! } : { kind: StartPlanKind.AskRepo, id: words[0]! };
  }

  return { kind: StartPlanKind.Invalid, message: `type <repo> <id> or <id>, such as ${holds[0] ?? "my-repo"} 123` };
}

/** The last non-empty stderr line without the CLI's `overbridge: ` prefix, else a line naming the command. */
function startError(repo: string, id: string, result: Finished): string {
  return childError(`overbridge start ${repo} ${id}`, result);
}

/**
 * Run `overbridge start <repo> <id>` as a child process, so its git fetch does not freeze the pane and its
 * output does not draw over it. The child inherits the session's environment, so it opens the new tab or focuses an existing one.
 * Resolves to the footer to show next: idle on success, the error otherwise.
 */
export async function runStart(repo: string, id: string, spawn: Spawner = spawnAsync): Promise<Footer> {
  const result = await spawn([...selfCommand(), "start", repo, id]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run overbridge start: ${errorMessage(cause)}` }));

  return result.code === 0 ? IDLE_FOOTER : { kind: FooterKind.Error, message: startError(repo, id, result) };
}

export const KillStepKind = { Refuse: "refuse", Arm: "arm", Kill: "kill" } as const;

export type KillStepKind = (typeof KillStepKind)[keyof typeof KillStepKind];

export type KillStep =
  | { kind: typeof KillStepKind.Refuse; message: string }
  | { kind: typeof KillStepKind.Arm; armedAtMs: number; message: string }
  | { kind: typeof KillStepKind.Kill };

/** What a press of `KILL_KEY` in `ws`'s sidebar does: the first arms the kill, a second within `CLEANUP_ARM_MS` confirms it. */
export function killStep(ws: string, armedAtMs: number | undefined, nowMs: number): KillStep {
  if (orchestrationTab(ws)) {
    return { kind: KillStepKind.Refuse, message: `${ws} is an orchestration tab; only a workspace can be killed` };
  }

  if (pressCleanup(armedAtMs, nowMs).confirmed) {
    return { kind: KillStepKind.Kill };
  }

  return { kind: KillStepKind.Arm, armedAtMs: nowMs, message: `press ${KILL_KEY} again within ${CLEANUP_ARM_MS / 1000}s to kill ${ws}; unsaved work is lost` };
}

/** The `a` key: `overbridge next` as a child, which picks the next tab needing the user and switches to it. */
function goNext(): void {
  spawnAsync([...selfCommand(), "next"])
    .then((done) => {
      if (done.code !== 0) reportError("sidebar", new Error(done.stderr), { what: "next failed" });
    })
    .catch((e) => reportError("sidebar", e, { what: "next failed" }));
}

/** Runs `overbridge icebox <ws>` as a child; resolves to idle, or the error when icebox refuses. */
export async function runFreeze(ws: string, spawn: Spawner = spawnAsync): Promise<Footer> {
  const result = await spawn([...selfCommand(), "icebox", ws]).catch((cause: unknown): Finished => ({ code: -1, stderr: `could not run overbridge icebox: ${errorMessage(cause)}` }));

  return result.code === 0 ? IDLE_FOOTER : { kind: FooterKind.Error, message: childError(`overbridge icebox ${ws}`, result) };
}

/**
 * The entry index under screen row `row`, given each entry's row `heights` and a list drawn from row `top`
 * for `rows` rows; undefined for none.
 */
export function entryAt(row: number, offset: number, heights: number[], rows: number, top = CHROME_TOP): number | undefined {
  let y = top;

  for (let i = offset; i < heights.length; i++) {
    if (y + heights[i]! > top + rows) return undefined;

    if (row < y + heights[i]!) return row >= y ? i : undefined;
    y += heights[i]!;
  }

  return undefined;
}

/** The entry index under a click on screen row `row`, in the Orchestration frame or the scrolled Workspaces one. */
function clickTarget(row: number, offset: number, heights: number[], rows: number, pinned: number): number | undefined {
  const pinnedRows = pinnedRowsFor(heights, pinned);

  if (row < pinnedRows) {
    return entryAt(row, 0, heights.slice(0, pinned), pinnedRows - 2, 1);
  }

  const hit = entryAt(row, offset, heights.slice(pinned), rows, pinnedRows + CHROME_TOP);

  return hit === undefined ? undefined : pinned + hit;
}

/** The list as the input sees it: the scroll offset, each entry's row height, the rows of the workspaces frame, and how many entries are pinned (the Orchestration frame's). */
interface ListLayout {
  offset: number;
  heights: number[];
  rows: number;
  pinned?: number;
}

/**
 * Which tab an input asks for, as an index into the whole list; undefined for none or for the current one.
 * Up/`k` and down/`j` step across both frames (no wrap), a click picks a row. The first `pinned`
 * entries are the Orchestration frame's; `offset` scrolls the rest. Digits go through `stepFor`.
 */
export function targetFor(input: Input, current: number, layout: ListLayout): number | undefined {
  let target: number | undefined;

  if (input.kind === "click") target = clickTarget(input.row, layout.offset, layout.heights, layout.rows, layout.pinned ?? 0);
  else if (input.key === "up" || input.key === "k") target = current - 1;
  else if (input.key === "down" || input.key === "j") target = current + 1;

  return inRange(target, layout.heights.length, current);
}

const inRange = (target: number | undefined, count: number, current: number) =>
  target !== undefined && target >= 0 && target < count && target !== current ? target : undefined;

/** What one input does: a tab to go to, a way to travel through the history, and the digit held after it. */
export interface Step {
  target?: number;
  travel?: Travel;
  /** A digit waiting for a second one; empty for none. */
  pending: string;
  /** A click hit this entry (the current one too): its Claude pane takes focus once the tab is shown. */
  clicked?: number;
}

const TRAVEL_KEYS: ReadonlyMap<string, Travel> = new Map([["left", Travel.Back], ["h", Travel.Back], ["right", Travel.Forward], ["l", Travel.Forward]]);

/** A digit key: held for a second digit when a two-digit number could start with it, else it picks that workspace. */
function digitStep(digit: string, current: number, layout: ListLayout, pending: string): Step {
  const count = layout.heights.length;
  const pinned = layout.pinned ?? 0;
  const numbered = count - pinned;

  if (pending) {
    const number = Number(pending + digit);

    return { target: inRange(pinned + (number <= numbered ? number : Number(pending)) - 1, count, current), pending: "" };
  }

  const held = Number(digit);

  if (held === 0) {
    return { pending: "" };
  }

  return numbered >= held * 10 ? { pending: digit } : { target: held <= numbered ? inRange(pinned + held - 1, count, current) : undefined, pending: "" };
}

/**
 * Like `targetFor`, plus ←/`h` and →/`l` for the history and one- or two-digit workspace numbers. Numbers count the
 * workspaces only: the first `pinned` (orchestration) entries have none. A digit is held in `pending` only when a
 * two-digit number could start with it; a second digit then picks that workspace, falling back to the held digit's own
 * when the number is past the end. Any other input drops a held digit.
 */
export function stepFor(input: Input, current: number, layout: ListLayout, pending = ""): Step {
  if (input.kind === "key" && /^[0-9]$/.test(input.key)) {
    return digitStep(input.key, current, layout, pending);
  }

  const way = input.kind === "key" ? TRAVEL_KEYS.get(input.key) : undefined;

  if (way !== undefined) {
    return { travel: way, pending: "" };
  }

  if (input.kind === "click") {
    const clicked = clickTarget(input.row, layout.offset, layout.heights, layout.rows, layout.pinned ?? 0);
    const target = inRange(clicked, layout.heights.length, current);

    return clicked === undefined ? { target, pending: "" } : { clicked, target, pending: "" };
  }

  return { target: targetFor(input, current, layout), pending: "" };
}

/** A click on `tab`'s card: go there and focus its Claude pane. On the tab already in view it does nothing, so the sidebar keeps focus. False when the switch failed. */
export function clickTab(self: string, tab: string, mux: Mux = defaultMux()): boolean {
  if (tab === self) return true;
  const moved = visitTab(self, tab, mux);

  if (moved) focusClaude(tab, mux);

  return moved;
}

/**
 * The tab a digit held by `self`'s sidebar goes to once the wait runs out. None when `focused` (the tab the multiplexer has
 * focused now) is another one, so leaving the tab some other way drops the digit instead of pulling you back.
 */
export function commitDigit(pending: string, list: Entry[], self: string, focused: string | undefined): number | undefined {
  if (!pending || focused !== self) {
    return undefined;
  }

  return inRange(pinnedCount(list) + Number(pending) - 1, list.length, list.findIndex((e) => e.tab === self));
}

/** Each sidebar records its multiplexer pane id here, so another tab's sidebar can focus it. */
const paneFile = (ws: string) => join(metaDir(), "sidebars", ws);

function registerPane(ws: string) {
  const id = defaultMux().ownPaneId();

  if (id === undefined) return;
  mkdirSync(join(metaDir(), "sidebars"), { recursive: true });
  writeFileSync(paneFile(ws), id);
}

const sidebarPane = (ws: string): string | undefined => {
  try {
    return readFileSync(paneFile(ws), "utf8").trim() || undefined;
  } catch {
    return undefined;
  }
};

/**
 * Switch to `tab` and focus its sidebar; false when the multiplexer could not go to the tab. Focusing a sidebar
 * that already has focus can fail, so its result is ignored.
 */
export function switchTab(tab: string, mux: Mux = defaultMux()): boolean {
  return mux.goToTab(tab, sidebarPane(tab)).ok;
}

/** Go from `self` to `tab`, picked any way but ← and →, recording the visit in the session's history. */
export function visitTab(self: string, tab: string, mux?: Mux): boolean {
  const before = readHistory();

  return moveWithHistory(before, visit(before, self), () => switchTab(tab, mux));
}

/** ← or → from `self`, skipping tabs no longer in `list`; false when there is nowhere to go or the switch failed. */
export function travelTab(self: string, way: Travel, list: Entry[], mux?: Mux): boolean {
  const before = readHistory();
  const moved = travel(before, way, self, new Set(list.map((e) => e.tab)));

  if (moved.target === undefined) {
    return false;
  }

  const target = moved.target;

  return moveWithHistory(before, moved.history, () => switchTab(target, mux));
}

/** Starts the CPU priority pass beside the sweep; a pass that fails to start is tried again on the next sweep, and a pane has nowhere to log it. */
function startSweepPass(): void {
  startSweep();
  startPriorityPass().catch((e) => reportError("sidebar", e, { what: "priority pass failed to start" }));
}

/** What the pane polls for `self`. The two flags live here: only these readers use them. */
function createReaders(self: string, feed: Pick<CardFeed, "current">): SidebarReaders {
  // an orchestration tab has no diff column
  let diffSeeded = orchestrationTab(self) !== undefined;
  let watchStarted = false;

  const keepAgent = (state: State) => {
    const w = state.workspaces[self];
    const focused = isFocused(self, readView());

    if (shouldKeepAgent(w, sessionEndedForGood(self), focused)) ensureAgentPane(self);

    if (!diffSeeded && focused) {
      diffSeeded = seedDiffPane(self) === DiffSeed.Done;
    }
  };

  return {
    tabOrder: () => readView().order,
    keepOrchestration: (order) => ensureOrchestrationTabs(order),
    // only on the tab being looked at: opening a pane focuses it, and whoever closed Claude's pane is there
    keepAgent: orchestrationTab(self) ? undefined : keepAgent,
    // with the server down, the sidebar that takes the sweep also runs the CPU priority pass the server would
    sweep: createSweepTrigger({ serverOwns: () => serverOwnsSweep(), claim: claimSweep, start: startSweepPass, now: Date.now }),
    readState: tryReadState,
    queue: () => readQueue(),
    entries: (order, state, queue) => withReceipt(entries(order, state, queue), self),
    reap: createReaper(),
    watch: (state) => {
      // obd runs the tick itself while its marker is fresh; the sidebars take it back the moment it is not
      if (!obdOwnsWatch(metaDir(), pidAlive)) watchTurn(state.watchAt, Date.now(), watchStarted ? WATCH_TICK_MS : WATCH_STARTUP_MS);
      watchStarted = true;
    },
    finish: createFinisher(),
    limits: readLimits,
    workingHours: () => configuredWorkingHours(),
    errors: createErrorHintReader(),
    // only the decorators that name the workspaces (the default) run for the cards
    decorate: decorateReader(() => specsFor("workspaces", configuredDecorators())),
    cards: () => feed.current(),
  };
}

interface PaneSize {
  height: number;
  width: number;
}

/** A bad `[sidebar] layout` must not close the pane before it can say so: fall back and show the message in the footer. */
interface LayoutSetting {
  setting: SidebarLayout;
  fault?: string;
}

function readLayoutSetting(): LayoutSetting {
  try {
    return { setting: sidebarLayout() };
  } catch (e) {
    return { setting: "auto", fault: errorMessage(e) };
  }
}

/** What feeding one input of a chunk leads to: carry on, drop the rest of the chunk, or leave. */
type ChunkStep = "next" | "stop" | "quit";

/** The running `overbridge sidebar` pane of `self`: what it shows, the keys it takes, and the timers that keep it drawn. */
class SidebarPane {
  private readonly self: string;
  /** Read once at start, so a pane left running across an upgrade shows the version it runs. */
  private readonly version = overbridgeVersion();
  private readonly readers: SidebarReaders;
  /** The state cards, read from the server in the background so a poll never waits on them. */
  private readonly cardFeed: CardFeed;
  /** The root config's `bindings`: read at start, then again only when the file changed (`bindingSource`), never on a poll. */
  private readonly bindings = bindingSource();
  private readonly keys: ReturnType<typeof createBindingController>;
  private readonly painter = createPanePainter();
  private readonly motion: ReturnType<typeof sidebarMotion>;
  private readonly layoutSetting: SidebarLayout;
  private readonly startFault: string | undefined;
  private readonly keyActions: ReadonlyMap<string, () => void>;
  private last: Model = EMPTY_MODEL;
  private offset = 0;
  private footer: Footer = IDLE_FOOTER;
  private footerRowCount = 0;
  /** The hotkey help panel (`HELP_KEY`): open or not, how far it is scrolled, and the rows and lines the last draw gave it. */
  private helpOpen = false;
  private helpOffset = 0;
  private helpRowCount = 0;
  private helpLineCount = 0;
  private pending = "";
  /** Space shows this pane's own card in full. Nothing extra is read until it is on. */
  private expanded = false;
  private view: CardView = {};
  private sortMode: SidebarSort = "alpha";
  /** The decorator whose groups head the list (`GROUP_KEY`); unset groups by lane. */
  private grouping: string | undefined;
  /** The decorators that gave any card of the last gather a sort, or a group: what `SORT_KEY` and `GROUP_KEY` cycle through. */
  private sortIds: string[] = [];
  private groupIds: string[] = [];
  /** The focused view (`FOCUS_KEY`): working and watched workspaces are left out of the list. */
  private focused = false;
  /** The gathered list before the focused view trims it, so toggling needs no new read. */
  private full: Entry[] = [];
  private killArmedAtMs: number | undefined;
  private digitTimer: ReturnType<typeof setTimeout> | undefined;
  /** What the last key press threw, shown in the footer until the next key press; a poll does not clear it. */
  private inputFault: string | undefined;
  private lastGatherAtMs = 0;
  private timer: ReturnType<typeof setInterval> | undefined;
  private events: ReturnType<typeof subscribeEvents> | undefined;
  private stopWatch: ReturnType<typeof watchState> | undefined;
  private resolveRun: (() => void) | undefined;

  constructor(self: string) {
    this.self = self;
    this.cardFeed = new CardFeed(readCards, () => this.draw(), (message) => reportError("sidebar", new Error(message), { what: "state cards" }));
    this.readers = createReaders(self, this.cardFeed);
    const layout = readLayoutSetting();
    this.layoutSetting = layout.setting;
    this.startFault = layout.fault;
    this.motion = this.readMotion();
    this.keys = createBindingController({
      pane: "sidebar",
      source: this.bindings,
      run: (b, target, input) => runBinding(b, target, input),
      rowById: (id) => (id === self ? this.ownRow() : undefined),
      settled: (o) => this.show(o.ok ? { kind: FooterKind.Note, message: o.message } : { kind: FooterKind.Error, message: o.message }),
      noun: "tab",
    });
    this.keyActions = this.keyActionTable();
  }

  /** Draws the pane and takes input until it quits. */
  run(): Promise<void> {
    return new Promise<void>((resolve) => {
      this.resolveRun = resolve;
      this.begin();
    });
  }

  private begin(): void {
    process.stdout.write(ENTER_SCREEN);
    this.painter.invalidate();
    process.stdin.setRawMode(true);
    process.stdin.resume();
    process.stdin.on("data", (buf) => this.onData(buf));
    onResize(process.stdout, () => this.draw(), () => this.painter.invalidate());

    // a burst of changes (every top cache refreshing at once) is one gather and paint per frame budget, not one each
    const paced = coalesce(() => this.tick());

    // a hidden tab's sidebar gathers only every HIDDEN_POLL_MS, and catches up on the first tick after its tab is focused
    // the server's event stream redraws as soon as a top cache changes. It does not let a hidden sidebar stop polling (unlike the top and perf panes): the gather also runs the reaper, reopens orchestration tabs and starts the sweep fallback, and no event wakes those
    this.events = subscribeEvents({
      onChange: (key) => {
        if (key.startsWith("top:") || key === "worklist") paced.request();
      },
      onConnection: (live) => {
        if (live) paced.request();
      },
    });
    this.timer = setInterval(() => this.tick(), POLL_MS);
    this.stopWatch = watchState(() => paced.request());
    this.cardFeed.start();
    this.draw();
  }

  private tick(): void {
    if (shouldPoll(this.self, readView(), this.lastGatherAtMs, Date.now())) {
      this.draw();
    }
  }

  private quit(): void {
    clearInterval(this.timer);
    this.cardFeed.stop();
    this.events?.stop();
    this.hold("");
    this.stopWatch?.();
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode(false);
    rmSync(paneFile(this.self), { force: true });
    this.resolveRun?.();
  }

  /** A bad `[sidebar] motion` must not end the pane: run still and say why in the footer until the next key press. */
  private readMotion(): ReturnType<typeof sidebarMotion> {
    try {
      return sidebarMotion();
    } catch (e) {
      this.inputFault = errorMessage(e);

      return Motion.Off;
    }
  }

  private size(): PaneSize {
    return { height: process.stdout.rows ?? 24, width: process.stdout.columns ?? 28 };
  }

  /** The group view `grouping` names, with its config's group order; undefined groups by lane. */
  private groupingOf(): Grouping | undefined {
    const id = this.grouping;

    return id === undefined ? undefined : { id, listed: configuredDecorators().find((d) => d.id === id)?.groups ?? [] };
  }

  private arrange() {
    return arrangeEntries(this.full, this.sortMode, this.focused, this.self, this.groupingOf());
  }

  /**
   * After a gather: which decorators gave a sort or a group (what the keys cycle through). A sort or group view stays while
   * its decorator is configured, even when a run gave nothing (a fetch that failed quietly), and goes when it is removed.
   */
  private noteOffered(): void {
    const specs = specsFor("workspaces", configuredDecorators());
    const configured = specs.map((d) => d.id);
    const decors = this.full.map((e) => e.decor);
    this.sortIds = decoratorsGiving(specs, decors, "sort");
    this.groupIds = decoratorsGiving(specs, decors, "group");
    this.sortMode = offeredSort(this.sortMode, configured);
    this.grouping = offeredGrouping(this.grouping, configured);
  }

  private hold(digit: string): void {
    clearTimeout(this.digitTimer);
    this.pending = digit;
    this.digitTimer = digit ? setTimeout(() => this.commit(), DIGIT_MS) : undefined;
  }

  /** Run `fn`; when it throws, the error goes to the footer instead of ending the pane. */
  private guarded(what: string, fn: () => void): void {
    try {
      fn();
    } catch (e) {
      this.inputFault = `${what}: ${errorMessage(e)}`;
    }
  }

  private commit(): void {
    this.guarded("go to tab", () => {
      const list = this.last.list;
      const target = commitDigit(this.pending, list, this.self, currentTab());
      this.hold("");

      if (target !== undefined) {
        visitTab(this.self, list[target]!.tab);
      }
    });
    this.draw();
  }

  /** Gather, then paint; neither may end the pane, so a failure is named in the footer and the next poll tries again. */
  private draw(): void {
    const { height, width } = this.size();
    this.lastGatherAtMs = Date.now();
    this.refresh();

    try {
      this.paintFrame(height, width);
    } catch (e) {
      this.painter.paint(frame([colorize(fit(`sidebar: ${errorMessage(e)}`, width), FAULT_COLOR)], height, width));
    }
  }

  private refresh(): void {
    try {
      // a half-typed two-digit number must keep meaning the same workspace, so the list holds still until it ends
      if (!this.pending) {
        this.last = gather(this.readers, { ...this.last, list: this.full });
        this.full = this.last.list;
        this.noteOffered();
        this.last = { ...this.last, list: this.arrange().list };

        // the focused sidebar's numbering is the one the user's keys follow; the @prs panel reads it. Unknown focus keeps the last mapping.
        if (readView().focused === this.self) publishDigits(this.last.list);
      }
    } catch (e) {
      this.last = { ...this.last, fault: `sidebar: ${errorMessage(e)}` };
    }
  }

  /** The help panel's lines for this draw; its row count and scroll follow them. */
  private helpPanel(inner: number, height: number): string[] {
    const text = this.helpOpen ? helpLines(helpGroups(this.self, this.bindings.bindings(), { groupKey: this.groupIds.length > 0, fault: this.bindings.fault() }), inner) : [];
    this.helpLineCount = text.length;
    this.helpRowCount = panelRows(this.helpOpen, height, text.length);
    this.helpOffset = scrollHelp(this.helpOffset, 0, text.length, this.helpRowCount);

    return text;
  }

  private paintFrame(height: number, width: number): void {
    const inner = Math.max(0, width - 4);
    const list = animate(this.last.list, Date.now(), this.motion);
    const current = Math.max(0, list.findIndex((e) => e.tab === this.self));
    const layout = layoutOf(readLayoutChoice(), this.layoutSetting);
    this.view = { ...viewFor(layout, width, this.expanded ? this.self : undefined, recentToolCalls), sort: this.sortMode, grouping: this.grouping, hidden: this.focused ? this.arrange().hidden : undefined };
    const heights = entryHeights(list, width, this.view);
    const pinned = pinnedCount(list);
    const workspaceHeights = heights.slice(pinned);
    const picked = list[current];
    const drawn = footerToDraw(this.footer, this.inputFault, this.last.fault ?? this.startFault ?? this.last.decorError ?? this.last.errorHint, picked?.section === Section.Orchestration ? picked.fault : undefined);
    this.footerRowCount = footerRows(drawn, inner).length;
    const helpText = this.helpPanel(inner, height);
    const rows = bodyRowsFor(height, pinnedRowsFor(heights, pinned), this.footerRowCount, this.helpRowCount);
    const scrolled = current >= pinned ? scrollFor(current - pinned, this.offset, workspaceHeights, rows) : this.offset;
    this.offset = clampScroll(scrolled, workspaceHeights, rows);
    const help = renderHelp(helpText, this.helpOffset, this.helpRowCount, width);
    const body = renderSidebar(list, current, { offset: this.offset, height, width, limits: this.last.limits, now: Date.now(), version: this.version, footer: drawn, view: this.view, help, workingHours: this.last.workingHours, finished: this.last.finished });
    this.painter.paint(frame(body, height, width));
  }

  private show(next: Footer): void {
    this.footer = next;
    this.draw();
  }

  /** This sidebar's own tab, the one row its bindings act on, with its ticket when the card names one. */
  private ownRow(): BindingRow {
    return { id: this.self, target: () => sidebarTarget(this.self, this.last.list.find((e) => e.tab === this.self)?.itemId) };
  }

  /** Show what a binding key or prompt input did: its prompt, a running note, or the line it left. */
  private showStep(step: BindingStep): void {
    if (step.kind === "prompt") {
      const prompt = this.keys.prompt();

      if (prompt) this.show({ kind: FooterKind.Prompt, prompt });
    } else if (step.kind === "started") this.show({ kind: FooterKind.Busy, id: step.label, verb: BusyVerb.Running });
    else if (step.kind === "note") this.show(step.message ? { kind: step.error ? FooterKind.Error : FooterKind.Note, message: step.message } : IDLE_FOOTER);
  }

  private submit(prompt: Prompt): void {
    const plan = parseStart(prompt, Object.keys(this.last.state.workspaces[this.self]?.repos ?? {}));

    switch (plan.kind) {
      case StartPlanKind.AskRepo:
        return this.show({ kind: FooterKind.Prompt, prompt: { text: "", id: plan.id } });
      case StartPlanKind.Invalid:
        return this.show({ kind: FooterKind.Error, message: plan.message });
      case StartPlanKind.Run:
        this.show({ kind: FooterKind.Busy, id: plan.id });

        return void runStart(plan.repo, plan.id).then((done) => this.show(done));
    }
  }

  /** The rest of an input chunk while a prompt is open: a binding's goes to its controller, the new-workspace one is edited here. */
  private promptTakes(rest: readonly Input[]): void {
    const footer = this.footer;

    if (footer.kind !== FooterKind.Prompt) return;

    if (footer.prompt.binding !== undefined) return this.showStep(this.keys.feed(rest));
    const step = promptChunk(footer.prompt, rest);

    if (step.kind === PromptStepKind.Cancel) this.show(IDLE_FOOTER);
    else if (step.kind === PromptStepKind.Submit) this.submit(step.prompt);
    else this.show({ kind: FooterKind.Prompt, prompt: step.prompt });
  }

  /** Feed one input to the footer; true when the footer took it and the sidebar keys skip it. */
  private footerTakes(input: Input): boolean {
    if (this.footer.kind === FooterKind.Error || this.footer.kind === FooterKind.Note) {
      this.show(IDLE_FOOTER);
    }

    if (input.kind === "key" && input.key === NEW_KEY) {
      if (this.footer.kind !== FooterKind.Busy) {
        this.show(EMPTY_PROMPT);
      }

      return true;
    }

    return false;
  }

  private onData(buf: Buffer | string): void {
    // one draw per chunk, so a fault from any key in it stays on screen
    this.inputFault = undefined;
    const inputs = decodeInput(buf.toString());

    for (let i = 0; i < inputs.length; i++) {
      const step = this.feed(inputs, i);

      if (step === "stop") break;

      if (step === "quit") return this.quit();
    }

    this.draw();
  }

  /** One input of a chunk: the open prompt or footer takes it, else it is a quit or a sidebar key. */
  private feed(inputs: readonly Input[], i: number): ChunkStep {
    const input = inputs[i]!;

    // an open prompt takes the rest of the chunk, so q, digits and the tail of a paste are typed, never sidebar keys
    if (this.footer.kind === FooterKind.Prompt) {
      this.guarded("key", () => this.promptTakes(inputs.slice(i)));
      this.hold("");

      return "stop";
    }

    let taken = false;
    this.guarded("key", () => {
      taken = this.footerTakes(input);
    });

    if (taken) {
      this.hold("");

      return "next";
    }

    // an open prompt takes q and ctrl-c as text and cancel, so quit only once the footer has passed on the key
    if (input.kind === "key" && (input.key === "q" || input.key === "ctrl-c")) return "quit";

    // a kill is confirmed only by two presses in a row, so any other input disarms it
    if (input.kind !== "key" || input.key !== KILL_KEY) {
      this.killArmedAtMs = undefined;
    }

    this.guarded("key", () => this.pressKey(input));

    return "next";
  }

  /** The help panel's own keys (open, close, scroll); true when it took the input. */
  private helpStep(input: Input): boolean {
    const help = helpKeyStep(this.helpOpen, input, this.size().height);

    if (help.kind === "pass") return false;
    this.hold("");

    if (help.kind === "scroll") this.helpOffset = scrollHelp(this.helpOffset, help.delta, this.helpLineCount, this.helpRowCount);
    else {
      this.helpOpen = help.kind === "toggle" ? !this.helpOpen : false;
      this.helpOffset = 0;

      // the panel lists the bindings, so it shows a config changed since the pane started
      if (this.helpOpen) this.bindings.reload();
    }

    return true;
  }

  /** A key the sidebar does not bind may be a binding; a start or freeze in progress keeps the footer, a binding's own run answers that it is busy. True when a binding took it. */
  private pressBinding(key: string): boolean {
    if (this.footer.kind === FooterKind.Busy && !this.keys.busy()) return false;
    const step = this.keys.press(key, this.ownRow());

    if (step.kind === "pass") return false;
    this.hold("");
    this.showStep(step);

    return true;
  }

  private pressKey(input: Input): void {
    if (this.helpStep(input)) return;
    const action = input.kind === "key" ? this.keyActions.get(input.key) : undefined;

    if (action) {
      this.hold("");

      return action();
    }

    if (input.kind === "key" && this.pressBinding(input.key)) return;
    this.followInput(input);
  }

  /** Moves by a click, an arrow, a digit or a history key. */
  private followInput(input: Input): void {
    // the list on screen, so a click lands on the card the user saw
    const list = this.last.list;
    const current = list.findIndex((e) => e.tab === this.self);
    const { height, width } = this.size();
    const heights = entryHeights(list, width, this.view);
    const pinned = pinnedCount(list);
    const rows = bodyRowsFor(height, pinnedRowsFor(heights, pinned), this.footerRowCount, this.helpRowCount);
    const step = stepFor(input, current, { offset: this.offset, heights, rows, pinned }, this.pending);
    this.hold(step.pending);

    if (step.clicked !== undefined) {
      clickTab(this.self, list[step.clicked]!.tab);
    } else if (step.travel !== undefined) {
      travelTab(this.self, step.travel, list);
    } else if (step.target !== undefined) {
      visitTab(this.self, list[step.target]!.tab);
    }
  }

  /** The sidebar's own keys, each run after the digit held is dropped. */
  private keyActionTable(): ReadonlyMap<string, () => void> {
    return new Map<string, () => void>([
      [NEXT_KEY, () => goNext()],
      [PERF_KEY, () => this.goPerf()],
      [ARTIFACTS_KEY, () => this.openArtifacts()],
      [REVIEW_KEY, () => this.review()],
      [FREEZE_KEY, () => this.freeze()],
      [KILL_KEY, () => this.kill()],
      [SORT_KEY, () => this.cycleSort()],
      [GROUP_KEY, () => this.cycleGroup()],
      [FOCUS_KEY, () => this.toggleFocus()],
      [LAYOUT_KEY, () => toggleLayoutChoice(this.layoutSetting, this.size().width)],
      [" ", () => this.toggleExpanded()],
    ]);
  }

  private goPerf(): void {
    const perf = this.last.list.find((e) => e.tab === PERF_TAB);

    if (perf && perf.tab !== this.self) visitTab(this.self, perf.tab);
  }

  private openArtifacts(): void {
    const err = openArtifactsOverlay(this.self);

    if (err) this.show({ kind: FooterKind.Error, message: err });
  }

  private review(): void {
    if (pendingProposals(metaDir(), this.self) === 0) {
      return this.show({ kind: FooterKind.Error, message: `${this.self} has no proposals waiting` });
    }

    return void spawnAsync([...selfCommand(), "propose", "open", "--ws", this.self])
      .then((done) => {
        if (done.code !== 0) this.show({ kind: FooterKind.Error, message: childError(`overbridge propose open`, done) });
      })
      .catch((e) => this.show({ kind: FooterKind.Error, message: errorMessage(e) }));
  }

  private freeze(): void {
    if (this.footer.kind === FooterKind.Busy) {
      return;
    }

    if (orchestrationTab(this.self)) {
      return this.show({ kind: FooterKind.Error, message: `${this.self} is an orchestration tab; only a workspace can be frozen` });
    }

    this.show({ kind: FooterKind.Busy, id: this.self, verb: BusyVerb.Freezing });

    return void runFreeze(this.self).then((done) => this.show(done));
  }

  private kill(): void {
    if (this.footer.kind === FooterKind.Busy) {
      return;
    }

    const step = killStep(this.self, this.killArmedAtMs, Date.now());
    this.killArmedAtMs = step.kind === KillStepKind.Arm ? step.armedAtMs : undefined;

    if (step.kind !== KillStepKind.Kill) {
      return this.show({ kind: FooterKind.Error, message: step.message });
    }

    const refusal = beginRemoval(this.self, { cause: CleanupCause.Kill });

    if (refusal !== undefined) this.show({ kind: FooterKind.Error, message: refusal });
  }

  private cycleSort(): void {
    this.sortMode = nextSidebarSort(this.sortMode, this.sortIds);
    this.last = { ...this.last, list: this.arrange().list };
  }

  private cycleGroup(): void {
    // only a decorator that gives groups has a group view; with none the key does nothing
    if (this.groupIds.length) {
      this.grouping = nextGrouping(this.grouping, this.groupIds);
      this.last = { ...this.last, list: this.arrange().list };
    }
  }

  private toggleFocus(): void {
    this.focused = !this.focused;
    this.last = { ...this.last, list: this.arrange().list };
  }

  private toggleExpanded(): void {
    if (this.footer.kind === FooterKind.Idle) this.expanded = !this.expanded;
  }
}

/** `overbridge sidebar [--ws]`. `q` or Ctrl-C quits. */
export async function sidebar(wsOpt?: string) {
  guardPane("sidebar");

  const self = (wsOpt === undefined ? undefined : orchestrationTab(wsOpt)?.tab) ?? requireWs(wsOpt);

  if (!process.stdin.isTTY) throw new Error("overbridge sidebar needs a terminal");
  registerPane(self);
  await new SidebarPane(self).run();
}

