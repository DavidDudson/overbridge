import { isDue } from "./stamp";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { timeoutMs } from "./timeouts";
import { reportError } from "./engine-error";
import { metaDir, selfCommand } from "./paths";
import { guardPane } from "./pane-paint";
import { onResize } from "./frame-budget";
import { type PrListCache, type PrListKind, readPrList } from "./prlist-data";
import { spawnCwd } from "./util";
import { age, CHROME, type PrRow, type ViewState } from "./pr-rows";
import { prsInput, prsKey } from "./decor-lists";
import { decorSignature, listDecorateReader, type ListDecorated } from "./decorators-run";
import { knownGhLogin } from "./value-cache";
import { spinner } from "./anim";
import { serverRefreshPrList } from "./server-client";
import { mentionScanError, silencedSet, spawnMentionRefresh, toggleMessage } from "./silence-refresh";
import { prsView } from "./prs-view";
import { ACTION_KEY, actionsOf, PrAction, WATCH_KEY } from "./pr-stage";
import { DEFAULT_REVIEWS_SORT, reviewsView } from "./reviews-view";
import { foldStacks, ownRow, ownRows, stackKeyOf, toggleStack } from "./pr-stacks";
import { sortPrRows } from "./pr-sort";
import { nextSort, type SortMode } from "./sort-mode";
import { Action, Keyset, moveSelection, resolve } from "./keys";
import { openDiffOverlay } from "./panes";
import { type Checklist, type Effect, openChecklist, renderChecklist, stepChecklist } from "./review-checklist";
import { readHeld, writeHeld } from "./review-held";
import { postHeld, realGh } from "./review-post";
import { reviewDismiss } from "./review-run";
import { decorated, forgetDecorations, reviewWsFor } from "./review-rows";
import { type State, tryReadState } from "./state";
import { findWatchKey, type WatchMark, watchMarks } from "./watch";
import { wsCells, type WsCell } from "./pr-workspace";
import { claimsOf } from "./pr-triage-run";
import { registeredSlug } from "./config";
import { displayStacks } from "./stack";
import { readAgentState } from "./agent-state";
import { tabOrder } from "./tab";
import { readDigits } from "./digits";
import { inWatchTurn } from "./watch-turn";
import { entries as sidebarEntries, Section, sortEntries } from "./sidebar";
import { loadRootLayers } from "./project-config";
import { errorMessage } from "./util";
import { decodeInput, ENTER_SCREEN, fitTail, frame, LEAVE_SCREEN } from "./term";
import { type BindingRow, type BindingStep, createBindingController } from "./binding-controller";
import { prTarget } from "./bindings";
import { bindingSource, runBinding } from "./bindings-run";

export { age, type PrRow };

export * from "./prlist-data";

export { readPrs, readReviews, refreshPrList } from "./prlist-refresh";

export const PRLIST_REFRESH_MS = 60_000;

/** Runs `overbridge prs act <action> <repo#n>` in a child, so the pane keeps drawing while `gh` runs. Its message is the first line out. */
export function actInChild(action: PrAction, row: PrRow): Promise<{ ok: boolean; message: string }> {
  return selfInChild(["prs", "act", action, `${row.repo}#${row.number}`, ...(row.head ? ["--head", row.head] : [])]);
}

/** Runs `overbridge <args>` in a child, so the pane keeps drawing. Its message is the first line out, or of its errors. */
async function selfInChild(args: readonly string[]): Promise<{ ok: boolean; message: string }> {
  const child = Bun.spawn({ cmd: [...selfCommand(), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe", detached: true });
  const [code, out, err] = await Promise.all([bounded(child, timeoutMs("refresh")), new Response(child.stdout).text(), new Response(child.stderr).text()]);
  const first = (code === 0 ? out : err || out).split("\n").find((l) => l.trim())?.trim();

  return { ok: code === 0, message: code === TIMED_OUT_CODE ? `timed out after ${timeoutMs("refresh") / 1000}s: check the PR before retrying` : (first ?? `${args.join(" ")} exited with code ${code}`) };
}

/** What a watch key does to `row`: the `overbridge watch` arguments to run and the progress to show meanwhile, or a message. */
export function watchKeyStep(key: string, row: PrRow | undefined, mark: WatchMark | undefined): { args: string[]; progress: string } | { message: string } | undefined {
  if (!row || row.merged || (key !== WATCH_KEY.toggle && key !== WATCH_KEY.wake)) return undefined;
  const ref = `${row.repo}#${row.number}`;

  if (key === WATCH_KEY.toggle) return { args: ["watch", "toggle", ref], progress: "toggling watch on" };

  if (!mark) return { message: `${ref} is not watched, so it has no workspace to wake` };

  return { args: ["watch", "wake", ref], progress: "waking the workspace of" };
}

/** The watch part of the view: watched rows by URL and when the watch last ran. */
export const watchViewOf = (state: Pick<State, "watching" | "watchAt">, rows: readonly PrRow[]) => ({
  marks: watchMarks(state, rows),
  checkedAt: state.watchAt,
  entries: new Map(
    rows.flatMap((r) => {
      const key = findWatchKey(state.watching, r.repo, r.number);
      const entry = key ? state.watching?.[key] : undefined;

      return entry ? [[r.url, entry] as const] : [];
    }),
  ),
});

/** `read` remembered per repo, for one pass only, so claims in one repo read its stack catalogs once. A throw is not remembered. */
function memoByRepo<T>(read: (repo: string) => T): (repo: string) => T {
  const seen = new Map<string, T>();

  return (repo) => {
    if (!seen.has(repo)) seen.set(repo, read(repo));

    return seen.get(repo)!;
  };
}

/** The workspace behind each PR of `rows`, from the real state, tab order and agent records. */
export function workspacesOf(state: State, rows: readonly PrRow[]): Map<string, WsCell> {
  // the numbers the focused sidebar published; before it has, the default order
  const numbers =
    readDigits() ??
    new Map(
      sortEntries(sidebarEntries(tabOrder(), state), "alpha")
        .filter((e) => e.section !== Section.Orchestration)
        .map((e, i) => [e.tab, i + 1] as const),
    );

  return wsCells(rows, {
    claims: claimsOf(state, { slugOf: registeredSlug, stacksOf: memoByRepo(displayStacks) }),
    watching: state.watching,
    numbers,
    exists: (ws) => state.workspaces[ws] !== undefined,
    stateOf: (ws) => readAgentState(ws),
    inWatchTurn: (ws) => inWatchTurn(metaDir(), ws),
    agentOf: (ws) => state.workspaces[ws]?.agent,
  });
}

/** An action waiting for its confirmation. */
export type Pending = { action: PrAction; row: PrRow } | undefined;

export interface KeyStep {
  /** What waits for a confirmation after this key. */
  pending: Pending;
  /** The action to run now. */
  run?: { action: PrAction; row: PrRow };
  message?: string;
  /** Whether the key meant something to the panel; an unhandled key falls through to the pane's own keys. */
  handled: boolean;
}

/**
 * One key of the panel's actions. A merge asks first (`y` or enter confirms, any other key cancels) and acts on the row as the
 * list holds it then (`current`), so a PR that has since moved, or lost the stage that allows the action, is not touched.
 */
export function keyStep(pending: Pending, key: string, chosen: PrRow | undefined, busy: boolean, current: (url: string) => PrRow | undefined): KeyStep {
  if (pending) {
    if (key !== "y" && key !== "enter") return { pending: undefined, message: "cancelled", handled: true };
    const row = current(pending.row.url);

    if (!row || !actionsOf(row).includes(pending.action)) return { pending: undefined, message: "the PR changed; not done", handled: true };

    return busy ? { pending: undefined, message: "busy, try again", handled: true } : { pending: undefined, run: { action: pending.action, row }, handled: true };
  }

  const action = actionForKey(key, chosen);

  if (!action || !chosen) return { pending: undefined, handled: false };

  if (busy) return { pending: undefined, message: "busy, try again", handled: true };

  if (action === PrAction.Merge) return { pending: { action, row: chosen }, message: confirmPrompt(chosen), handled: true };

  return { pending: undefined, run: { action, row: chosen }, handled: true };
}

/** The footer text while a merge waits for its confirmation. */
export const confirmPrompt = (row: PrRow): string => `merge ${row.repo}#${row.number}? y/enter to confirm, any other key cancels`;

/** The key's panel action for `row` (`m`, `y`, `u`, `R`, `A`), when the row's stage allows it. */
export function actionForKey(key: string, row: PrRow | undefined): PrAction | undefined {
  if (!row || row.merged) return undefined;
  const allowed = actionsOf(row);

  // `A` is auto-merge on, or off when it is already on
  return allowed.find((a) => ACTION_KEY[a].key === key);
}

export const SEARCH_FIELDS = "number,title,url,repository,author,isDraft,updatedAt";

/** The `gh search prs` command for a list. No orgs means every owner `gh` can see. */
export function searchCommand(kind: PrListKind, orgs: readonly string[]): string[] {
  return [
    "gh", "search", "prs",
    kind === "prs" ? "--author=@me" : "--review-requested=@me",
    "--state=open",
    ...orgs.map((o) => `--owner=${o}`),
    "--sort=updated",
    "--limit=100",
    "--json", SEARCH_FIELDS,
  ];
}

interface SearchHit {
  number: number;
  title: string;
  url: string;
  repository: { nameWithOwner: string };
  author: { login: string };
  isDraft: boolean;
  updatedAt: string;
}

/** Rows from `gh search prs --json` output. */
export function rowsFromSearch(json: string): PrRow[] {
  const hits: SearchHit[] = JSON.parse(json);

  return hits.map((h) => ({
    repo: h.repository.nameWithOwner,
    number: h.number,
    title: h.title,
    url: h.url,
    author: h.author?.login ?? "",
    draft: h.isDraft,
    updatedAt: h.updatedAt,
  }));
}

/** Runs `overbridge <kind> refresh` in a child, so the pane keeps drawing while `gh` runs. */
export async function refreshPrListInChild(kind: PrListKind, o: { force?: boolean } = {}): Promise<{ ok: boolean; error: string }> {
  const child = Bun.spawn({ cmd: [...selfCommand(), kind, "refresh", ...(o.force ? ["--force"] : [])], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe", detached: true });
  const [code, stderr] = await Promise.all([bounded(child, timeoutMs("refresh")), new Response(child.stderr).text()]);
  const first = stderr.split("\n").find((l) => l.trim())?.trim();

  return code === 0 ? { ok: true, error: "" } : { ok: false, error: code === TIMED_OUT_CODE ? `${kind} refresh timed out after ${timeoutMs("refresh") / 1000}s` : (first ?? `${kind} refresh exited with code ${code}`) };
}

/** Refresh through the server when one answers, so the rate-limit pause applies; else in a child. */
export async function refreshPrListAny(kind: PrListKind, o: { force?: boolean } = {}, server = serverRefreshPrList, child = refreshPrListInChild): Promise<{ ok: boolean; error: string }> {
  return (await server(kind, o)) ?? (await child(kind, o));
}

/** The view of each list: how its rows are ordered for the cursor and drawn. */
const VIEWS = { prs: prsView, reviews: reviewsView } as const;

/** The panel's tables, top to bottom: my PRs, then the reviews asked of me. */
export const KINDS: readonly PrListKind[] = ["prs", "reviews"];

/** The panel as screen rows for one list. Pure, so it is snapshot-tested. */
export function renderPrList(kind: PrListKind, rows: readonly PrRow[], selected: number, offset: number, height: number, width: number, message = "", now = Date.now()): string[] {
  return VIEWS[kind].render(rows, { selected, offset, height, width, message, now });
}

/** The fewest lines a table keeps: its frame and one row. */
export const minHeight = (kind: PrListKind): number => (VIEWS[kind].chrome ?? CHROME) + 1;

/** The lines a table needs to show every row it has (one for its empty note). */
export function heightNeeded(kind: PrListKind, rows: readonly PrRow[]): number {
  const view = VIEWS[kind];

  return (view.chrome ?? CHROME) + Math.max(1, view.lineCount(rows));
}

/**
 * The lines of `total` each table gets, top first. Both fit: the PRs take what they need and the reviews the rest.
 * Otherwise a table that needs less than half keeps what it needs and the other takes what is left; else they split it.
 * A pane too short for both frames shows only the `focus` table.
 */
export function splitHeight(total: number, prsNeed: number, reviewsNeed: number, prsMin: number, reviewsMin: number, focus: PrListKind): [number, number] {
  if (total < prsMin + reviewsMin) {
    return focus === "prs" ? [total, 0] : [0, total];
  }

  const half = Math.floor(total / 2);
  const prs = prsNeed + reviewsNeed <= total || prsNeed <= half ? prsNeed : reviewsNeed <= total - half ? total - reviewsNeed : half;
  const top = Math.max(prsMin, Math.min(prs, total - reviewsMin));

  return [top, total - top];
}

/** Which table has the cursor, and its row there. */
export interface PanelCursor {
  focus: PrListKind;
  selected: number;
}

/** Where the cursor goes for a move key: within the focused table, then over its edge into the other one. */
export function moveAcross(action: Action | undefined, focus: PrListKind, selected: number, lengths: Record<PrListKind, number>): PanelCursor {
  const other: PrListKind = focus === "prs" ? "reviews" : "prs";

  if (action === Action.Down && focus === "prs" && selected >= lengths.prs - 1 && lengths.reviews > 0) return { focus: other, selected: 0 };

  if (action === Action.Up && focus === "reviews" && selected === 0 && lengths.prs > 0) return { focus: other, selected: lengths.prs - 1 };

  if (action === Action.Top && lengths.prs > 0) return { focus: "prs", selected: 0 };

  if (action === Action.Bottom && lengths.reviews > 0) return { focus: "reviews", selected: lengths.reviews - 1 };

  return { focus, selected: moveSelection(action, selected, lengths[focus]) };
}

/** One list of the panel: its rows, cursor, scroll, footer and the refresh running for it. */
interface ListState {
  cache: PrListCache;
  selected: number;
  offset: number;
  message: string;
  /** What the last action said; it outlives the refresh that follows, until the next key. */
  note: string;
  busy: boolean;
  startedAt: number;
  forceNext: boolean;
}

/** `overbridge prs`: the Pull Requests tab, my PRs above the reviews asked of me. `first` is the table the cursor starts in. */
export async function prPanel(first: PrListKind = "prs") {
  guardPane("prs");

  const listOf = (kind: PrListKind): ListState => {
    const cache = readPrList(kind);

    return { cache, selected: 0, offset: 0, message: cache.error ? `error: ${cache.error}` : "", note: "", busy: false, startedAt: 0, forceNext: false };
  };

  const lists: Record<PrListKind, ListState> = { prs: listOf("prs"), reviews: listOf("reviews") };

  let focus: PrListKind = first;
  let sort: SortMode = DEFAULT_REVIEWS_SORT;
  /** Stacks shown layer by layer, by their bottom PR's URL; every other stack is one summary row. */
  let expanded: ReadonlySet<string> = new Set();

  // only the reviews table sorts; the PRs list keeps the order its source gave
  const rowsOf = (kind: PrListKind) => {
    const rows = kind === "reviews" ? sortPrRows(decorated(lists.reviews.cache.rows), sort) : lists.prs.cache.rows;

    return VIEWS[kind].order(foldStacks(rows, expanded));
  };

  // the post checklist (or a pending dismiss) that has the keys while it is open
  let overlay: Checklist | undefined;
  let confirmDismiss: string | undefined;
  // with the watch off, its old entries are not shown, so W cannot act on them
  const watchOn = loadRootLayers().watch.enabled;
  /** The watch entries and last tick, re-read on the slow tick and after a watch key; a state it cannot read shows nothing watched. */
  let watchFacts: Pick<State, "watching" | "watchAt"> = {};
  let wsFacts: ReadonlyMap<string, WsCell> = new Map();
  /** The root config's `bindings`: read at start, then only when the file changed. */
  const bindings = bindingSource();

  const readWatchFacts = () => {
    const { state } = tryReadState();
    watchFacts = watchOn ? { watching: state.watching, watchAt: state.watchAt } : {};

    try {
      wsFacts = workspacesOf(state, lists.prs.cache.rows);
    } catch (e) {
      // a workspace column that cannot be read is left empty, never a dead pane
      reportError("panes", e, { what: "workspace column" });
      wsFacts = new Map();
    }
  };

  readWatchFacts();

  /** The decorators of the Pull Requests tab, over both tables' rows as cached: none naming `prs` means nothing gathered or run. */
  const decorate = listDecorateReader("prs");
  let prDecor: ListDecorated | undefined;

  /** One decorate turn; whether what the rows show changed, so a redraw is worth it. */
  const decorTurn = (): boolean => {
    const before = decorSignature(prDecor);
    prDecor = decorate(() => {
      // the login from the cache only: a pane never waits on `gh`
      const input = prsInput(lists.prs.cache.rows, lists.reviews.cache.rows, knownGhLogin());

      return { input, key: prsKey(input) };
    });

    return decorSignature(prDecor) !== before;
  };

  const draw = () => {
    const height = process.stdout.rows ?? 24;
    const width = process.stdout.columns ?? 80;

    if (overlay) {
      process.stdout.write(frame(renderChecklist(overlay, width, height), height, width));

      return;
    }

    const rows = { prs: rowsOf("prs"), reviews: rowsOf("reviews") };
    const heights = splitHeight(height, heightNeeded("prs", rows.prs), heightNeeded("reviews", rows.reviews), minHeight("prs"), minHeight("reviews"), focus);
    const now = Date.now();

    const drawn = KINDS.flatMap((kind, i) => {
      const view = VIEWS[kind];
      const list = lists[kind];
      const tableHeight = heights[i]!;

      if (tableHeight === 0) {
        return [];
      }

      list.selected = Math.min(list.selected, Math.max(0, rows[kind].length - 1));
      const body = Math.max(1, tableHeight - (view.chrome ?? CHROME));
      const focused = kind === focus;

      // a view that draws more lines than rows (section headers) scrolls by line; only the focused table follows the cursor
      if (focused && view.scroll) {
        list.offset = view.scroll(rows[kind], list.selected, list.offset, body);
      } else {
        list.offset = Math.min(list.offset, Math.max(0, view.lineCount(rows[kind]) - body));
      }

      const prompt = focused ? keys.promptText() : undefined;
      // a long prompt keeps its end, and so its cursor, on screen
      const typed = prompt ? fitTail(prompt, width - 4) : "";
      // a decorator that failed says so where the legend is, unless the list has something of its own to say
      const said = list.message || (prDecor?.error ? `error: ${prDecor.error}` : "");
      const message = typed || (list.busy ? `${spinner(now)} ${said}` : said);
      const ui: ViewState = { selected: focused ? list.selected : -1, offset: list.offset, height: tableHeight, width, message, now, sort, silenced: silencedSet(rows[kind]), bound: keys.legend(), decor: prDecor?.decor };

      if (kind === "prs") {
        if (watchOn) ui.watch = watchViewOf(watchFacts, rows.prs);
        ui.workspaces = wsFacts;
      }

      return view.render(rows[kind], ui);
    });

    process.stdout.write(frame(drawn, height, width));
  };

  /** Replace a list's rows; the cursor stays on the same PR when the new order moves it. */
  const installCache = (kind: PrListKind, next: PrListCache) => {
    const list = lists[kind];
    const url = rowsOf(kind)[list.selected]?.url;
    list.cache = next;
    const moved = rowsOf(kind).findIndex((r) => r.url === url);

    if (moved >= 0) list.selected = moved;

    if (kind === "prs") readWatchFacts();
  };

  /** An action waiting for y/enter: a merge cannot be undone, so it asks first. */
  let confirming: Pending;

  /** Run `run` in a child while the PRs footer shows `progress`, then show its message and run `after`. */
  const runChild = (progress: string, row: PrRow, run: () => Promise<{ ok: boolean; message: string }>, after: () => void) => {
    const list = lists.prs;

    if (list.busy) return;
    list.busy = true;
    list.message = `${progress} ${row.repo}#${row.number}…`;
    draw();
    void run()
      .catch((e: Error) => {
        reportError("panes", e, { what: "pr action" });

        return { ok: false, message: e.message };
      })
      .then((result) => {
        list.busy = false;
        list.note = result.ok ? result.message : `error: ${result.message}`;
        list.message = list.note;
        draw();
        after();
      });
  };

  /** The workspace a review request's binding acts on: its review environment, else a workspace of the user's on the PR. */
  const reviewWorkspace = (row: PrRow): string | undefined => {
    const { state } = tryReadState();

    return reviewWsFor(state, row) ?? workspacesOf(state, [row]).get(row.url)?.ws;
  };

  /** A PR row as a binding sees it, in list `kind`: found again by its link once the list moved, its workspace looked up when it runs. */
  const prRow = (kind: PrListKind, row: PrRow): BindingRow => ({
    id: `${kind} ${row.url}`,
    target: () => prTarget(row, kind === "reviews" ? reviewWorkspace(row) : wsFacts.get(row.url)?.ws),
  });

  /** The list the running binding's footer belongs to. */
  let boundKind: PrListKind = focus;

  const keys = createBindingController({
    pane: "prs",
    source: bindings,
    run: (b, target, input) => runBinding(b, target, input),
    rowById: (id) => {
      const kind: PrListKind = id.startsWith("reviews ") ? "reviews" : "prs";
      const url = id.slice(kind.length + 1);
      const row = rowsOf(kind).map(ownRow).find((r) => r.url === url);

      return row ? prRow(kind, row) : undefined;
    },
    settled: (outcome) => {
      const list = lists[boundKind];
      list.note = outcome.ok ? outcome.message : `error: ${outcome.message}`;
      list.message = list.note;
      // re-read what the pane shows, so a change the binding made appears
      installCache(boundKind, readPrList(boundKind));
      readWatchFacts();
      draw();
    },
    noun: "PR",
  });

  /** Show what a binding key or prompt input did in list `kind`'s footer; an open prompt draws itself. */
  const showStep = (kind: PrListKind, step: BindingStep) => {
    const list = lists[kind];

    if (step.kind === "note") {
      list.note = step.error && step.message ? `error: ${step.message}` : step.message;
      list.message = list.note;
    } else if (step.kind === "started") {
      boundKind = kind;
      list.message = `${step.label}…`;
    }
  };

  // the change shows up in the list only after a full read
  const act = (action: PrAction, row: PrRow) => runChild(ACTION_KEY[action].word, row, () => actInChild(action, row), () => refresh("prs", true));

  // a wake can recreate the workspace, so it runs in a child too
  const watchAct = (args: string[], progress: string, row: PrRow) =>
    runChild(progress, row, () => selfInChild(args), () => {
      readWatchFacts();
      draw();
    });

  const refresh = (kind: PrListKind, force = false) => {
    const list = lists[kind];

    // a refresh redraws the footer, which would wipe the merge prompt the next key answers
    if (kind === "prs" && confirming) return;

    // nor move the rows under a binding's prompt; it runs once the prompt has closed
    if (kind === focus && keys.prompt()) return;

    if (list.busy) {
      // the read running may keep the old rows; the user's `r` must still get a full read once it ends
      list.forceNext ||= force;

      return;
    }

    list.busy = true;
    list.startedAt = Date.now();
    list.message = "refreshing…";
    draw();
    void refreshPrListAny(kind, { force }).then((result) => {
      installCache(kind, readPrList(kind));
      list.message = list.note || (result.ok ? (list.cache.error ? `error: ${list.cache.error}` : mentionScanError()) : `error: ${result.error}`);
      list.busy = false;
      list.message ||= spawnMentionRefresh();
      // a bindings block that would not load says so after a refresh, as it does on an unbound key
      const fault = bindings.fault();

      if (!list.message && fault) list.message = `error: ${fault}`;
      draw();

      if (list.forceNext) {
        list.forceNext = false;
        refresh(kind, true);
      }
    });
  };

  /** Run what the checklist asked for. A send posts after one draw, so the pane shows "posting…" first. */
  const runEffect = (effect: Effect | undefined) => {
    const list = lists.reviews;

    if (!effect) return;

    if (effect.kind === "save" && overlay) {
      // the agent may have held new findings (the PR moved) while this was open: never write the old ones over them
      const now = readHeld(overlay.ws);

      if (now?.head !== effect.held.head || now?.at !== overlay.held.at) {
        overlay = undefined;
        list.message = "the feedback was refreshed while this was open; open it again";
      } else writeHeld(overlay.ws, effect.held);
    }
    else if (effect.kind === "close") overlay = undefined;
    else if (effect.kind === "send" && overlay) {
      const { ws, held: confirmed } = overlay;
      overlay = undefined;
      list.message = "posting…";
      draw();

      try {
        list.message = postHeld(ws, { event: effect.event, withComments: effect.withComments, dryRun: false, force: false, confirmed }, realGh).message;
      } catch (e) {
        reportError("panes", e, { what: "post held review" });
        list.message = `error: ${errorMessage(e)}`;
      }

      forgetDecorations();
    }
  };

  /** A key on a review request: the diff, the post checklist, an approval or a dismissal. Nothing is sent from here. */
  const onReviewKey = (row: PrRow, action: Action) => {
    const list = lists.reviews;
    const { state, fault } = tryReadState();

    if (fault) {
      list.message = `error: ${fault}`;

      return;
    }

    const ws = reviewWsFor(state, row);

    if (!ws) {
      list.message = "no review environment for this PR (is review-env on, and is the repo registered?)";

      return;
    }

    if (action === Action.View) {
      list.message = openDiffOverlay(ws) ?? "";

      return;
    }

    if (action === Action.Dismiss) {
      confirmDismiss = ws;
      list.message = `dismiss ${ws} and stop reviewing this PR? y / any key cancels`;

      return;
    }

    const held = readHeld(ws);

    if (!held) {
      list.message = "feedback is not prepared yet: the agent is still reviewing";

      return;
    }

    overlay = openChecklist(ws, held, action === Action.Approve);
  };

  /** Silence or un-silence every PR a row stands for together, so a folded stack's layers follow its bottom PR. */
  const silenceAll = (prs: readonly PrRow[]): string => {
    const [bottom, ...layers] = prs;

    if (!bottom) {
      return "";
    }

    const label = `${bottom.repo}#${bottom.number}${layers.length ? ` and the ${layers.length} PR(s) stacked on it` : ""}`;
    const message = toggleMessage(bottom, label);
    const silenced = silencedSet([bottom]).has(bottom.url);
    const failed = layers.filter((l) => silencedSet([l]).has(l.url) !== silenced).map((l) => toggleMessage(l, `${l.repo}#${l.number}`)).find((m) => m.startsWith("error: "));

    return failed ?? message;
  };

  /** Expand or fold the stack of the selected row; folding from a layer puts the cursor on the summary. */
  const toggleSelectedStack = (row: PrRow) => {
    const key = stackKeyOf(row);
    const list = lists[focus];

    if (!key) {
      list.message = "not part of a stack";

      return;
    }

    expanded = toggleStack(expanded, key);
    list.selected = Math.max(0, rowsOf(focus).findIndex((r) => r.stack?.key === key));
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
    const inputs = decodeInput(data);

    for (const [i, input] of inputs.entries()) {
      if (input.kind !== "key") continue;
      const list = lists[focus];
      list.note = "";
      const shown = rowsOf(focus)[list.selected];
      // a folded stack's keys act on its bottom PR, never on the summary drawn for it
      const chosen = shown ? ownRow(shown) : undefined;

      if (overlay) {
        const next = stepChecklist(overlay, input.key);
        overlay = next.state;
        runEffect(next.effect);
        continue;
      }

      if (confirmDismiss) {
        lists.reviews.message = input.key === "y" ? reviewDismiss(confirmDismiss) : "";
        confirmDismiss = undefined;
        forgetDecorations();
        continue;
      }

      // an open prompt takes the rest of the chunk, so q, y and the tail of a paste are typed, never pane keys
      if (keys.prompt()) {
        showStep(focus, keys.feed(inputs.slice(i)));
        break;
      }

      const step = focus === "prs" || confirming ? keyStep(confirming, input.key, focus === "prs" ? chosen : undefined, lists.prs.busy, (url) => rowsOf("prs").map(ownRow).find((r) => r.url === url)) : undefined;

      if (step?.handled) {
        confirming = step.pending;

        if (step.message) lists.prs.message = step.message;

        if (step.run) act(step.run.action, step.run.row);
        continue;
      }

      const watchStep = watchOn && focus === "prs" && !step?.pending ? watchKeyStep(input.key, chosen, chosen ? watchViewOf(watchFacts, [chosen]).marks.get(chosen.url) : undefined) : undefined;

      if (watchStep && chosen) {
        if ("message" in watchStep) list.message = watchStep.message;
        else watchAct(watchStep.args, watchStep.progress, chosen);
        continue;
      }

      const action = resolve(focus === "reviews" ? Keyset.reviews : Keyset.prs, input.key);

      if (action === Action.Quit) quit();
      else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) {
        const next = moveAcross(action, focus, list.selected, { prs: rowsOf("prs").length, reviews: rowsOf("reviews").length });
        focus = next.focus;
        lists[focus].selected = next.selected;
      } else if (action === Action.NextTable) {
        focus = focus === "prs" ? "reviews" : "prs";
      } else if (action === Action.Expand && shown) {
        toggleSelectedStack(shown);
      } else if (action === Action.Sort) {
        // the cursor stays on the same PR when the order changes under it
        const url = rowsOf("reviews")[lists.reviews.selected]?.url;
        sort = nextSort(sort);
        lists.reviews.selected = Math.max(0, rowsOf("reviews").findIndex((r) => r.url === url));
      } else if (action === Action.Silence && shown) {
        list.message = silenceAll(ownRows(shown));
      } else if (action === Action.Refresh) {
        keys.reload();
        refresh(focus, true);
      } else if (focus === "reviews" && chosen && (action === Action.View || action === Action.Post || action === Action.Approve || action === Action.Dismiss)) onReviewKey(chosen, action);
      else if ((action === Action.Open || action === Action.Enter) && chosen) {
        Bun.spawn({ cmd: ["gh", "pr", "view", "--web", chosen.url], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore" });
      } else if (action === undefined) {
        // a key the pane does not bind may be a binding: one runs at a time, beside a refresh, and a prompt keeps its PR
        showStep(focus, keys.press(input.key, chosen ? prRow(focus, chosen) : undefined));
      }
    }

    draw();
  });
  onResize(process.stdout, draw);
  setInterval(() => {
    for (const kind of KINDS) {
      if (isDue(Math.max(lists[kind].cache.at, lists[kind].startedAt), Date.now(), PRLIST_REFRESH_MS)) refresh(kind);
    }

    // a decorator's run lands on a later turn: redraw once its rows do
    if (decorTurn()) draw();
  }, 1000);
  setInterval(() => {
    for (const kind of KINDS) {
      const latest = readPrList(kind);

      if (latest.at > lists[kind].cache.at) installCache(kind, latest);
    }

    readWatchFacts();
    draw();
  }, 5000);
  setInterval(() => {
    if (KINDS.some((kind) => lists[kind].busy || VIEWS[kind].animated(rowsOf(kind)))) draw();
  }, 250);
  decorTurn();
  draw();

  for (const kind of KINDS) {
    if (lists[kind].cache.at === 0) refresh(kind);
  }

  await new Promise(() => {});
}
