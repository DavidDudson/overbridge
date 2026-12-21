import { ADMIN_MARK, isAdmin } from "./admin";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { type Progress, reviewNote, StageGroup } from "./progress";
import { readLocalFacts } from "./progress-facts";
import { type AgentState, glyphFor, readAgentDetail, readTooling, UNKNOWN_GLYPH } from "./agent-state";
import { iceboxHint } from "./icebox-suggest";
import { awaitsLocalReview, liveMark, markText } from "./cleanup-mark";
import type { QueueView } from "./check-tickets";
import { sortBy } from "./sort-mode";
import { compareByDecor, type Decor, decorSortId, groupOrder, isDecorSort, NO_GROUP, type SidebarSort } from "./decorators";
import { badgeLabel, type TabBadge } from "./tab-badge";
import { readBadge } from "./tab-badge-read";
import { metaDir, selfCommand } from "./paths";
import { type Gauge, readGauge, readReceipt, type Receipt } from "./gauge";
import { ORCHESTRATION_TABS, type OrchestrationTab } from "./orchestration";
import { type Held, keptFindings, readHeld } from "./review-held";
import { isIceboxed, isRemoving, isWorkspaceState, RemovalBlock, readState, type Removing, type State, type WorkspaceState, workspaceFault } from "./state";
import { childError, type Finished, type Spawner, spawnAsync } from "./child";
import { Finish } from "./finish";
import { isResting, watchedWorkspaces } from "./watch";
import { stackBranches } from "./stack";
import { readPriorityReportCached } from "./cpu-priority";
import { readAsleepCached } from "./pressure-state";
import { cardId, cardLabel, readTopCacheChecked, type PrStatus, type TopCache } from "./top";
import { defaultMux, type Mux } from "./mux";
import { tabOrder } from "./tab";
import { errorMessage, isRecord, naturalSort } from "./util";
import { CardLane, cardLane, type StateCard } from "./state-card";

import { pendingProposals } from "./change-proposal-store";

// the keys keep their old public path
export { PERF_TAB } from "./sidebar-keys";


/** The sidebar frame an entry is drawn in. */
export const Section = { Orchestration: "orchestration", Workspaces: "workspaces", LocalReview: "local review", Reviews: "reviews", Watching: "watching" } as const;

export type Section = (typeof Section)[keyof typeof Section];

/** The divided groups of the Workspaces frame, top to bottom. */
export const Lane = { Waiting: "waiting", Checking: "checking", Watching: "watching", Working: "working", NeedsYou: "needs you", LocalReview: "awaiting local review", Stopped: "stopped", Reviews: "reviews" } as const;

export type Lane = (typeof Lane)[keyof typeof Lane];

const LANE_ORDER: readonly Lane[] = [Lane.Waiting, Lane.Checking, Lane.Watching, Lane.Working, Lane.NeedsYou, Lane.LocalReview, Lane.Stopped, Lane.Reviews];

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
const stacksOf = (cache: Pick<TopCache, "links">): NonNullable<Entry["stacks"]> =>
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
const prsOf = (cache: Pick<TopCache, "links">): NonNullable<Entry["prs"]> =>
  cache.links.flatMap((l) => (l.pr && l.pr.claimed !== false ? [{ number: l.pr.number, status: l.status ?? "unknown" }] : []));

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
function workspaceOrder(order: string[], state: State): { ws: string; section: Section }[] {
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

/** The entry fields that decide a lane. */
type LaneFacts = Pick<Entry, "state" | "finish" | "section" | "fault" | "error" | "blocked" | "unsaved" | "checks" | "card">;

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

/** What the row under the limits shows; idle shows no row. */
export const FooterKind = { Idle: "idle", Error: "error" } as const;

export type FooterKind = (typeof FooterKind)[keyof typeof FooterKind];

export type Footer = { kind: typeof FooterKind.Idle } | { kind: typeof FooterKind.Error; message: string };

const IDLE_FOOTER: Footer = { kind: FooterKind.Idle };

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

/** Each sidebar records its multiplexer pane id here, so another tab's sidebar can focus it. */
const paneFile = (ws: string) => join(metaDir(), "sidebars", ws);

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
