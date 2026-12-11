import { cachedRead } from "./gauge";
import { ICON } from "./icons";
import { metaDir } from "./paths";
import { reportError } from "./engine-error";
import { localReviewRows } from "./local-review";
import type { Thrown } from "./log";
import { listRequests } from "./request-store";
import { tryReadState } from "./state";
import { waitingCount, type Waiting } from "./requests-view";
import { rank } from "./pm/worklist";
import type { CiState, HealthInput } from "./pr-look";
import { prListPath, type PrListKind } from "./prlist-data";
import { type Silenceable, silencedNow } from "./silence";
import { type BadgeIcon, badgeFromIcons, badgeOf, type TabBadge } from "./tab-badge";
import { STAGE_LOOK, stageOf, type StageInput } from "./pr-stage";
import { isNumber, isRecord, isString, type Json } from "./util";
import { isWorkRow, worklistPath } from "./worklist-data";
import { workInput } from "./worklist-look";

// cachedRead keys on the parser's identity, so every parser here is a module-level function.

const CI_STATES = ["success", "failure", "pending", "none"] as const satisfies readonly CiState[];

const isCiState = (v: Json | undefined): v is CiState => CI_STATES.some((s) => s === v);

/** One cached PR row as the fields a badge reads; anything the cache holds that is not a row is skipped. */
function healthInputs(row: Json): HealthInput[] {
  if (!isRecord(row)) return [];
  const { mergeable, ci, decision } = row;
  const input: HealthInput = { draft: row.draft === true };

  if (isString(mergeable)) input.mergeable = mergeable;

  if (isCiState(ci)) input.ci = ci;

  if (isString(decision)) input.decision = decision;

  return [input];
}

/** Whether a cached row is silenced now; nothing is silenced by default. */
export type SilencedTest = (row: Silenceable) => boolean;

const noneSilenced: SilencedTest = () => false;

/** A cached row as silence reads it, or undefined when it has no URL. */
function toSilenceable(row: Json): Silenceable | undefined {
  if (!isRecord(row) || !isString(row.url)) return undefined;
  const out: Silenceable = { url: row.url };

  if (row.group === "direct" || row.group === "team") out.group = row.group;

  if (isString(row.seenAt)) out.seenAt = row.seenAt;

  return out;
}

const loud = (silenced: SilencedTest) => (row: Json): boolean => {
  const item = toSilenceable(row);

  return item === undefined || !silenced(item);
};

/** One cached `@prs` row as what the stage reads; a merged row is not waiting on anything. */
function stageInputs(row: Json): StageInput[] {
  const [health] = healthInputs(row);

  if (!health || !isRecord(row) || row.merged === true) return [];
  const input: StageInput = { ...health };

  if (isString(row.mergeState)) input.mergeState = row.mergeState;

  if (isNumber(row.humanThreads)) input.humanThreads = row.humanThreads;

  for (const key of ["reviewRequested", "queued", "autoMerge"] as const) {
    if (row[key] === true) input[key] = true;
  }

  return [input];
}

/** The `@prs` badge: one icon per PR by stage, and a count per stage as its status line (`󰉁1 󰅙2 󰗠1`). */
function stageBadge(rows: Json[], silenced: SilencedTest): TabBadge {
  const stages = rows.filter(loud(silenced)).flatMap(stageInputs).map(stageOf);

  const icons = stages.map((s) => {
    const { icon, alt, color, rank } = STAGE_LOOK[s];
    const out: BadgeIcon = { icon, color, rank };

    if (alt) out.alt = alt;

    return out;
  });

  const badge = badgeFromIcons(icons);
  const counts = badge.icons.map((i) => i.icon).filter((icon, at, all) => all.indexOf(icon) === at).map((icon) => `${icon}${badge.icons.filter((i) => i.icon === icon).length}`);

  return counts.length ? { ...badge, summary: counts.join(" ") } : badge;
}

/** A PR list cache file as its badge, leaving out silenced rows; undefined when it holds no `rows`. */
export function prBadgeFromCache(raw: Json, silenced: SilencedTest = noneSilenced, kind: PrListKind = "reviews"): TabBadge | undefined {
  if (!isRecord(raw) || !Array.isArray(raw.rows)) return undefined;

  return kind === "prs" ? stageBadge(raw.rows, silenced) : badgeOf(raw.rows.filter(loud(silenced)).flatMap(healthInputs));
}

const asJson = (raw: Json): Json => raw;

/** The badge of a PR list tab (`prs` or `reviews`). */
export function prListBadge(kind: PrListKind): TabBadge | undefined {
  const raw = cachedRead(prListPath(kind), asJson);

  return raw === undefined ? undefined : prBadgeFromCache(raw, silencedNow(), kind);
}

/** The Pull Requests tab's badge: my PRs by stage, then the reviews asked of me as one count (`${ICON.Comments}3`). */
export function prPanelBadge(prs: TabBadge | undefined, reviews: TabBadge | undefined): TabBadge | undefined {
  if (!prs || !reviews) return prs ?? reviews;
  const badge = badgeFromIcons([...prs.icons, ...reviews.icons]);
  const summary = [prs.summary, reviews.count ? `${ICON.Comments}${reviews.count}` : undefined].filter(Boolean).join(" ");

  return summary ? { ...badge, summary } : badge;
}

/** The work list cache as its badge: open items that are not silenced, since a done item needs nothing. */
export function workBadgeFromCache(raw: Json, silenced: SilencedTest = noneSilenced): TabBadge | undefined {
  return isRecord(raw) && Array.isArray(raw.rows) ? badgeOf(rank(raw.rows.filter(isWorkRow)).flatMap((r) => (r.status === "done" || silenced(r) ? [] : [workInput(r)]))) : undefined;
}

/** The @requests badge: one icon per request waiting, a warning for one from a turn with outside text. */
export function requestsBadgeOf(waiting: Waiting): TabBadge {
  const icons: BadgeIcon[] = [
    ...Array.from({ length: waiting.tainted }, () => ({ icon: ICON.Alert, color: "red" as const, rank: 0 })),
    ...Array.from({ length: waiting.count - waiting.tainted }, () => ({ icon: ICON.Hand, color: "yellow" as const, rank: 1 })),
  ];

  return badgeFromIcons(icons);
}

const reportRow = (ws: string, e: Thrown): void => reportError("local-review", e, { what: "read a local review row", ws });

export function localReviewBadgeOf(count: number): TabBadge {
  return badgeFromIcons(Array.from({ length: count }, () => ({ icon: ICON.Hand, color: "purple" as const, rank: 1 })));
}

export function localReviewBadge(): TabBadge | undefined {
  const { state, fault } = tryReadState();

  return fault ? undefined : localReviewBadgeOf(localReviewRows(state, reportRow).length);
}

export function requestsBadge(meta: string = metaDir()): TabBadge | undefined {
  try {
    return requestsBadgeOf(waitingCount(listRequests(meta), Date.now()));
  } catch {
    return undefined;
  }
}

export function workBadge(): TabBadge | undefined {
  const raw = cachedRead(worklistPath(), asJson);

  return raw === undefined ? undefined : workBadgeFromCache(raw, silencedNow());
}
