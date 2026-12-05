import { metaDir, selfCommand } from "./paths";
import { type PrListKind, readPrList } from "./prlist-data";
import { spawnCwd } from "./util";
import { age, CHROME, type PrRow, type ViewState } from "./pr-rows";
import { spinner } from "./anim";
import { serverRefreshPrList } from "./server-client";
import { mentionScanError, silencedSet, spawnMentionRefresh, toggleMessage } from "./silence-refresh";
import { prsView } from "./prs-view";
import { ACTION_KEY, actionsOf, PrAction, WATCH_KEY } from "./pr-stage";
import { DEFAULT_REVIEWS_SORT, reviewsView } from "./reviews-view";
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
import { decodeInput, ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";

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
  const child = Bun.spawn({ cmd: [...selfCommand(), ...args], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const [code, out, err] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
  const first = (code === 0 ? out : err || out).split("\n").find((l) => l.trim())?.trim();

  return { ok: code === 0, message: first ?? `${args.join(" ")} exited with code ${code}` };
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
  const child = Bun.spawn({ cmd: [...selfCommand(), kind, "refresh", ...(o.force ? ["--force"] : [])], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe" });
  const [code, stderr] = await Promise.all([child.exited, new Response(child.stderr).text()]);
  const first = stderr.split("\n").find((l) => l.trim())?.trim();

  return code === 0 ? { ok: true, error: "" } : { ok: false, error: first ?? `${kind} refresh exited with code ${code}` };
}

/** Refresh through the server when one answers, so the rate-limit pause applies; else in a child. */
export async function refreshPrListAny(kind: PrListKind, o: { force?: boolean } = {}, server = serverRefreshPrList, child = refreshPrListInChild): Promise<{ ok: boolean; error: string }> {
  return (await server(kind, o)) ?? (await child(kind, o));
}

/** The view of each list: how its rows are ordered for the cursor and drawn. */
const VIEWS = { prs: prsView, reviews: reviewsView } as const;

/** The panel as screen rows. Pure, so it is snapshot-tested. */
export function renderPrList(kind: PrListKind, rows: readonly PrRow[], selected: number, offset: number, height: number, width: number, message = "", now = Date.now()): string[] {
  return VIEWS[kind].render(rows, { selected, offset, height, width, message, now });
}

/** `overbridge prs` / `overbridge reviews`: the pane of an orchestration tab. */
export async function prListPane(kind: PrListKind) {
  const view = VIEWS[kind];
  let cache = readPrList(kind);
  let sort: SortMode = DEFAULT_REVIEWS_SORT;
  // only the reviews tab sorts; the PRs list keeps the order its source gave
  const rowsOf = () => view.order(kind === "reviews" ? sortPrRows(decorated(cache.rows), sort) : cache.rows);
  // the post checklist (or a pending dismiss) that has the keys while it is open
  let overlay: Checklist | undefined;
  let confirmDismiss: string | undefined;
  let selected = 0;
  let offset = 0;
  let message = cache.error ? `error: ${cache.error}` : "";
  let busy = false;
  let startedAt = 0;
  // with the watch off, its old entries are not shown, so W cannot act on them
  const watchOn = kind === "prs" && loadRootLayers().watch.enabled;
  /** The watch entries and last tick, re-read on the slow tick and after a watch key; a state it cannot read shows nothing watched. */
  let watchFacts: Pick<State, "watching" | "watchAt"> = {};
  let wsFacts: ReadonlyMap<string, WsCell> = new Map();

  const readWatchFacts = () => {
    const { state } = tryReadState();
    watchFacts = watchOn ? { watching: state.watching, watchAt: state.watchAt } : {};

    try {
      wsFacts = kind === "prs" ? workspacesOf(state, cache.rows) : new Map();
    } catch {
      // a workspace column that cannot be read is left empty, never a dead pane
      wsFacts = new Map();
    }
  };

  readWatchFacts();

  const draw = () => {
    const height = process.stdout.rows ?? 24;
    const width = process.stdout.columns ?? 80;
    const rows = rowsOf();
    selected = Math.min(selected, Math.max(0, rows.length - 1));
    const body = Math.max(1, height - (view.chrome ?? CHROME));

    // a view that draws more lines than rows (section headers) scrolls by line
    if (view.scroll) {
      offset = view.scroll(rows, selected, offset, body);
    } else {
      if (selected < offset) offset = selected;

      if (selected >= offset + body) offset = selected - body + 1;
    }

    if (overlay) {
      process.stdout.write(frame(renderChecklist(overlay, width, height), height, width));

      return;
    }

    const ui: ViewState = { selected, offset, height, width, message: busy ? `${spinner(Date.now())} ${message}` : message, now: Date.now(), sort, silenced: silencedSet(rows) };

    if (watchOn) ui.watch = watchViewOf(watchFacts, rows);

    if (kind === "prs") ui.workspaces = wsFacts;
    process.stdout.write(frame(view.render(rows, ui), height, width));
  };

  /** Replace the rows; the cursor stays on the same PR when the new order moves it. */
  const installCache = (next: typeof cache) => {
    const url = rowsOf()[selected]?.url;
    cache = next;
    const moved = rowsOf().findIndex((r) => r.url === url);

    if (moved >= 0) selected = moved;

    if (kind === "prs") readWatchFacts();
  };

  let forceNext = false;
  /** What the last action said; it outlives the refresh that follows, until the next key. */
  let note = "";
  /** An action waiting for y/enter: a merge cannot be undone, so it asks first. */
  let confirming: Pending;

  /** Run `run` in a child while the footer shows `progress`, then show its message and run `after`. */
  const runChild = (progress: string, row: PrRow, run: () => Promise<{ ok: boolean; message: string }>, after: () => void) => {
    if (busy) return;
    busy = true;
    message = `${progress} ${row.repo}#${row.number}…`;
    draw();
    void run()
      .catch((e: Error) => ({ ok: false, message: e.message }))
      .then((result) => {
        busy = false;
        note = result.ok ? result.message : `error: ${result.message}`;
        message = note;
        draw();
        after();
      });
  };

  // the change shows up in the list only after a full read
  const act = (action: PrAction, row: PrRow) => runChild(ACTION_KEY[action].word, row, () => actInChild(action, row), () => refresh(true));

  // a wake can recreate the workspace, so it runs in a child too
  const watchAct = (args: string[], progress: string, row: PrRow) =>
    runChild(progress, row, () => selfInChild(args), () => {
      readWatchFacts();
      draw();
    });

  const refresh = (force = false) => {
    // a refresh redraws the footer, which would wipe the merge prompt the next key answers
    if (confirming) return;

    if (busy) {
      // the read running may keep the old rows; the user's `r` must still get a full read once it ends
      forceNext ||= force;

      return;
    }

    busy = true;
    startedAt = Date.now();
    message = "refreshing…";
    draw();
    void refreshPrListAny(kind, { force }).then((result) => {
      installCache(readPrList(kind));
      message = note || (result.ok ? (cache.error ? `error: ${cache.error}` : mentionScanError()) : `error: ${result.error}`);
      busy = false;
      message ||= spawnMentionRefresh();
      draw();

      if (forceNext) {
        forceNext = false;
        refresh(true);
      }
    });
  };

  /** Run what the checklist asked for. A send posts after one draw, so the pane shows "posting…" first. */
  const runEffect = (effect: Effect | undefined) => {
    if (!effect) return;

    if (effect.kind === "save" && overlay) {
      // the agent may have held new findings (the PR moved) while this was open: never write the old ones over them
      const now = readHeld(overlay.ws);

      if (now?.head !== effect.held.head || now?.at !== overlay.held.at) {
        overlay = undefined;
        message = "the feedback was refreshed while this was open; open it again";
      } else writeHeld(overlay.ws, effect.held);
    }
    else if (effect.kind === "close") overlay = undefined;
    else if (effect.kind === "send" && overlay) {
      const { ws, held: confirmed } = overlay;
      overlay = undefined;
      message = "posting…";
      draw();

      try {
        message = postHeld(ws, { event: effect.event, withComments: effect.withComments, dryRun: false, force: false, confirmed }, realGh).message;
      } catch (e) {
        message = `error: ${errorMessage(e)}`;
      }

      forgetDecorations();
    }
  };

  /** A key on a review request: the diff, the post checklist, an approval or a dismissal. Nothing is sent from here. */
  const onReviewKey = (row: PrRow, action: Action) => {
    const { state, fault } = tryReadState();

    if (fault) {
      message = `error: ${fault}`;

      return;
    }

    const ws = reviewWsFor(state, row);

    if (!ws) {
      message = "no review environment for this PR (is review-env on, and is the repo registered?)";

      return;
    }

    if (action === Action.View) {
      message = openDiffOverlay(ws) ?? "";

      return;
    }

    if (action === Action.Dismiss) {
      confirmDismiss = ws;
      message = `dismiss ${ws} and stop reviewing this PR? y / any key cancels`;

      return;
    }

    const held = readHeld(ws);

    if (!held) {
      message = "feedback is not prepared yet: the agent is still reviewing";

      return;
    }

    overlay = openChecklist(ws, held, action === Action.Approve);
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
      note = "";
      const chosen = rowsOf()[selected];

      if (overlay) {
        const next = stepChecklist(overlay, input.key);
        overlay = next.state;
        runEffect(next.effect);
        continue;
      }

      if (confirmDismiss) {
        message = input.key === "y" ? reviewDismiss(confirmDismiss) : "";
        confirmDismiss = undefined;
        forgetDecorations();
        continue;
      }

      const step = kind === "prs" ? keyStep(confirming, input.key, chosen, busy, (url) => rowsOf().find((r) => r.url === url)) : undefined;

      if (step?.handled) {
        confirming = step.pending;

        if (step.message) message = step.message;

        if (step.run) act(step.run.action, step.run.row);
        continue;
      }

      const watchStep = watchOn && !step?.pending ? watchKeyStep(input.key, chosen, chosen ? watchViewOf(watchFacts, [chosen]).marks.get(chosen.url) : undefined) : undefined;

      if (watchStep && chosen) {
        if ("message" in watchStep) message = watchStep.message;
        else watchAct(watchStep.args, watchStep.progress, chosen);
        continue;
      }

      const action = resolve(kind === "reviews" ? Keyset.reviews : Keyset.prs, input.key);

      if (action === Action.Quit) quit();
      else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, rowsOf().length);
      else if (action === Action.Sort) {
        // the cursor stays on the same PR when the order changes under it
        const url = rowsOf()[selected]?.url;
        sort = nextSort(sort);
        selected = Math.max(0, rowsOf().findIndex((r) => r.url === url));
      } else if (action === Action.Silence && chosen) {
        message = toggleMessage(chosen, `${chosen.repo}#${chosen.number}`);
      } else if (action === Action.Refresh) refresh(true);
      else if (kind === "reviews" && chosen && (action === Action.View || action === Action.Post || action === Action.Approve || action === Action.Dismiss)) onReviewKey(chosen, action);
      else if ((action === Action.Open || action === Action.Enter) && chosen) {
        Bun.spawn({ cmd: ["gh", "pr", "view", "--web", chosen.url], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore" });
      }
    }

    draw();
  });
  process.stdout.on("resize", draw);
  setInterval(() => {
    if (Date.now() - Math.max(cache.at, startedAt) >= PRLIST_REFRESH_MS) refresh();
  }, 1000);
  setInterval(() => {
    const latest = readPrList(kind);

    if (latest.at > cache.at) installCache(latest);

    if (kind === "prs") readWatchFacts();
    draw();
  }, 5000);
  setInterval(() => {
    if (busy || view.animated(rowsOf())) draw();
  }, 250);
  draw();

  if (cache.at === 0) refresh();
  await new Promise(() => {});
}
