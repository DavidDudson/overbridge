import { bounded } from "./bounded";
import { timeoutMs } from "./timeouts";
import { subscribeEvents } from "./events-client";
import { onResize } from "./frame-budget";
import { selfCommand } from "./paths";
import { detailLines, filterRanked } from "./pm/worklist-filter";
import { noClass, rank, type Ranked, type RowClass, rowRepos, type WorkRow } from "./pm/worklist";
import { FooterKind, runStart } from "./sidebar";
import { serverRefreshWorklist } from "./server-client";
import { readWorklist, WORKLIST_REFRESH_MS, type WorklistCache } from "./worklist-data";

export * from "./worklist-data";

import { spawnCwd } from "./util";
import { openBrowser } from "./apps";
import { spinner } from "./anim";
import { silencedTitle } from "./silence";
import { mentionScanError, silencedSet, spawnMentionRefresh, toggleMessage } from "./silence-refresh";
import { statusGlyph, workAnimated } from "./worklist-look";
import { loadQueues, rowClassOf } from "./worklist-class";
import { Action, Keyset, legendOf, moveSelection, resolve } from "./keys";
import { bold, boxBottom, boxRow, boxTop, cell, colorize, decodeInput, dim, ENTER_SCREEN, fit, fitTail, frame, inverse, LEAVE_SCREEN, stripControl, textWidth } from "./term";
import { fieldCells, fieldColumns, fieldHeader, type ListDecor, paintedTail, plainCell, ticketsInput, ticketsKey, titleCell } from "./decor-lists";
import { decorSignature, listDecorateReader, type ListDecorated } from "./decorators-run";
import { createFrozenController } from "./frozen-run";
import { watchState } from "./state";
import { type BindingRow, type BindingStep, createBindingController } from "./binding-controller";
import { ticketTarget, workspaceForItem } from "./bindings";
import { bindingSource, claimedBranches, runBinding } from "./bindings-run";
import { markCell, type SortState, sortRows, sortTitle } from "./table-sort";
import { epicCell, readyLabel, resortTickets, SORT_COLUMNS } from "./worklist-sort";

/** What the Tickets tab shows: the ranked tickets, or the frozen workspaces, ticketed or not. */
export const WorkView = { Tickets: "tickets", Frozen: "frozen" } as const;

export type WorkView = (typeof WorkView)[keyof typeof WorkView];

/** How often the frozen view re-reads state, so ages move and a missed watch event is caught. */
const FROZEN_REFRESH_MS = 30_000;

// the legend already fills 120 columns, so it names `s sort` only and a shorter `o open`; `<`/`>` and `S` are in the `?` help panel
const LIST_LEGEND = legendOf(Keyset.worklist, { [Action.Enter]: "", [Action.In]: "detail", [Action.New]: "start", [Action.Open]: "open", [Action.SortPrev]: "", [Action.SortDir]: "", [Action.View]: "frozen" });
const DETAIL_LEGEND = legendOf(Keyset.worklistDetail, { [Action.New]: "start in a workspace" });

/** Rows the frame uses besides the item rows: top border, header, reasons, legend, bottom border. */
const CHROME = 5;

/** Width of the epic column. */
const EPIC_WIDTH = 24;

/** Columns a row uses before the epic column: glyph, rank, ready, stream and item, with their gaps. */
const ROW_PREFIX_WIDTH = 35;

/** The narrowest title the epic column may leave. */
const MIN_TITLE_WIDTH = 20;


type ClassOf = (row: WorkRow) => RowClass | undefined;

/** Each row's priority class from its repos' committed config; no class when the repos cannot be read, so the list keeps ranking. */
export function loadClassOf(rows: readonly WorkRow[]): ClassOf {
  try {
    const queues = loadQueues(new Set(rows.flatMap(rowRepos)));

    return rowClassOf((repo) => queues.get(repo));
  } catch {
    return noClass;
  }
}

/** The list `overbridge worklist show` prints for a Claude: one ranked row per line, then the repos that could not be read. */
export function showWorklist(cache: WorklistCache, classOf?: ClassOf): string[] {
  const rows = rank(cache.rows, classOf).map((r) => `${r.rank}\t${r.ready ? "ready" : r.status}\t${r.key}\t${r.title}\t${r.reasons.join(", ")}`);

  return [...(rows.length ? rows : ["nothing assigned to you"]), ...cache.notes.map((n) => `note: ${n}`)];
}

export interface RefreshResult {
  ok: boolean;
  /** The first line the child printed to stderr, or its exit code, when it failed. */
  error: string;
}

/** Starts a process and resolves with its exit code and stderr. */
export type RefreshSpawner = (cmd: string[]) => Promise<{ code: number; stderr: string }>;

const spawnRefresh: RefreshSpawner = async (cmd) => {
  const child = Bun.spawn({ cmd, cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "pipe", detached: true });
  const [code, stderr] = await Promise.all([bounded(child, timeoutMs("refresh")), new Response(child.stderr).text()]);

  return { code, stderr };
};

/** Runs `overbridge worklist refresh` in a child, so the pane keeps drawing and taking keys while the boards are read. */
/** Refresh through the server when one answers, else in a child. The server reads each board once per window however many callers ask. */
export async function refreshWorklistAny(o: { force?: boolean } = {}, server: (o: { force?: boolean }) => Promise<RefreshResult | undefined> = serverRefreshWorklist, child: () => Promise<RefreshResult> = refreshInChild): Promise<RefreshResult> {
  return (await server(o)) ?? (await child());
}

export async function refreshInChild(spawn: RefreshSpawner = spawnRefresh, self: string[] = selfCommand()): Promise<RefreshResult> {
  const { code, stderr } = await spawn([...self, "worklist", "refresh"]);
  const firstLine = stderr.split("\n").find((l) => l.trim())?.trim();

  return code === 0 ? { ok: true, error: "" } : { ok: false, error: firstLine ?? `worklist refresh exited with code ${code}` };
}

/** The prompt shown while choosing which repo to start an item in. Digits pick; the list is at most nine long. */
export const repoPrompt = (key: string, repos: readonly string[]) =>
  `start ${key} in: ${repos.slice(0, 9).map((r, i) => `${i + 1} ${r}`).join("  ")}   esc cancel`;

/** The repo a digit key picks from `repos`, or undefined when the key is not one of the offered digits. */
export function pickRepo(key: string, repos: readonly string[]): string | undefined {
  const n = /^[1-9]$/.test(key) ? Number(key) : 0;

  return n > 0 && n <= Math.min(9, repos.length) ? repos[n - 1] : undefined;
}

/** What `renderWorklist` draws beside the list: where it scrolls to, how big it is, and the line under it. */
export interface WorklistRender {
  selected: number;
  offset: number;
  height: number;
  width: number;
  message?: string | undefined;
  notes?: string[] | undefined;
  filter?: string | undefined;
  now?: number | undefined;
  silenced?: ReadonlySet<string> | undefined;
  /** The legend of the bindings the pane has, appended to its own. */
  bound?: string | undefined;
  sort?: SortState | undefined;
  decor?: ListDecor | undefined;
}

/** How wide the columns of one list are: the epic column when it fits, and the decorators' columns beside the title. */
interface ListLayout {
  inner: number;
  hasEpic: boolean;
  fields: ReturnType<typeof fieldColumns>;
}

function layoutOf(list: readonly Ranked[], width: number, decor: ListDecor | undefined): ListLayout {
  const inner = width - 4;
  // only Jira sets an epic, so a list without one keeps the width for titles
  // the epic column shows only when the title still gets MIN_TITLE_WIDTH columns beside it
  const hasEpic = list.some((r) => r.epic) && inner >= ROW_PREFIX_WIDTH + EPIC_WIDTH + 1 + MIN_TITLE_WIDTH;

  // a decorator's columns take what the title can spare beyond MIN_TITLE_WIDTH, the last ones giving way first
  return { inner, hasEpic, fields: fieldColumns(decor, inner - ROW_PREFIX_WIDTH - (hasEpic ? EPIC_WIDTH + 1 : 0), MIN_TITLE_WIDTH) };
}

function headerLine(layout: ListLayout, sort: SortState | undefined): string {
  // no sort leaves every cell as it was; a sorted column gets ▲/▼ in its padding (markCell keeps the widths)
  const mark = (label: string, padded: string, id: string, last = false) => markCell(padded, label, sort, id, last);
  const epic = layout.hasEpic ? `${mark("epic", fit("epic", EPIC_WIDTH), "epic")} ` : "";
  const header = `${"".padEnd(2)} ${mark("#", "#".padEnd(3), "rank")} ${mark("ready", "ready".padEnd(5), "ready")} ${mark("stream", "stream".padEnd(6), "stream")} ${mark("item", "item".padEnd(14), "item")} ${epic}${fieldHeader(layout.fields)}${mark("title", "title", "title", true)}`;

  return boxRow(dim(fit(header, layout.inner)));
}

/** What a list row needs besides the row: the layout, which items are silenced, and the decorators' cells. */
interface RowContext {
  layout: ListLayout;
  silenced: ReadonlySet<string>;
  now: number;
  decor: ListDecor | undefined;
}

function listRow(r: Ranked, isSelected: boolean, ctx: RowContext): string {
  const { inner, hasEpic, fields } = ctx.layout;
  const glyph = statusGlyph(r, ctx.now);
  const extra = ctx.decor?.rows.get(r.key);
  const epic = hasEpic ? `${fit(epicCell(r), EPIC_WIDTH)} ` : "";
  const before = `${cell(glyph.icon, 2)} ${String(r.rank).padEnd(3)} ${readyLabel(r).padEnd(5)} ${`s${r.stream}`.padEnd(6)} ${r.key.slice(0, 14).padEnd(14)} ${epic}${fieldCells(fields, extra)}`;
  const title = silencedTitle(stripControl(r.title), ctx.silenced.has(r.url));
  const muted = ctx.silenced.has(r.url);

  if (!extra?.badges.length) {
    const text = fit(`${before}${title}`, inner);

    return boxRow(isSelected ? inverse(text) : muted ? dim(text) : colorize(text, glyph.color));
  }

  // a row with badges keeps them after its title, each in its own colour unless the row is selected or silenced
  const head = fit(before, Math.min(inner, textWidth(before)));
  const titled = titleCell(title, extra.badges, Math.max(0, inner - textWidth(head)));
  const plain = `${head}${plainCell(titled)}`;

  return boxRow(isSelected ? inverse(plain) : muted ? dim(plain) : `${colorize(`${head}${titled.title}`, glyph.color)}${paintedTail(titled)}`);
}

/** The line under the list: the pane's message, the last good list's error, or the legend. */
function statusRow(o: WorklistRender, inner: number): string {
  const notes = o.notes ?? [];
  const shown = o.message || (notes[0] ? `error: ${notes[0]}${notes.length > 1 ? ` (+${notes.length - 1} more)` : ""}; showing the last good list` : "");

  if (shown.startsWith("error: ")) return boxRow(colorize(fit(shown, inner), "red"));

  if (shown) return boxRow(bold(fit(shown, inner)));

  return boxRow(dim(fit(o.bound ? `${LIST_LEGEND}   ${o.bound}` : LIST_LEGEND, inner)));
}

/**
 * The panel as screen rows: a table of ranked items with the selected row inverted, then the selected
 * row's reasons and a legend. `decor` (the decorators of the Tickets list) adds columns before the title and badges after
 * it, by item key. Pure, so it is snapshot-tested.
 */
export function renderWorklist(list: Ranked[], o: WorklistRender): string[] {
  const layout = layoutOf(list, o.width, o.decor);
  const { inner } = layout;
  const body = Math.max(1, o.height - CHROME);
  const filter = o.filter ?? "";
  const ctx: RowContext = { layout, silenced: o.silenced ?? new Set(), now: o.now ?? Date.now(), decor: o.decor };
  const by = sortTitle(o.sort, SORT_COLUMNS);
  const visible = list.slice(o.offset, o.offset + body);
  const rows: string[] = [boxTop(by ? `Tickets · ${by}` : "Tickets", o.width), headerLine(layout, o.sort)];

  for (const [i, r] of visible.entries()) rows.push(listRow(r, o.offset + i === o.selected, ctx));

  const empty = filter ? `nothing matches /${filter}` : "nothing assigned to you";

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit(empty, inner)) : fit("", inner)));
  const chosen = list[o.selected];
  rows.push(boxRow(fit(chosen ? `why: ${chosen.reasons.join(", ")}` : "", inner)));
  rows.push(statusRow(o, inner));
  rows.push(boxBottom(o.width, filter ? `${list.length} match /${filter}` : `${list.length} open`));

  return rows;
}

/** The detail view as screen rows: the item's facts, then a legend. Pure, so it is tested. */
export function renderDetail(item: Ranked, all: readonly Ranked[], height: number, width: number, message = ""): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - 3);
  const lines = detailLines(item, all).slice(0, body);

  return [boxTop("Ticket", width), ...lines.map((l) => boxRow(fit(l, inner))), ...Array.from({ length: body - lines.length }, () => boxRow(fit("", inner))), boxRow(message ? bold(fit(message, inner)) : dim(fit(DETAIL_LEGEND, inner))), boxBottom(width, item.key)];
}

/** Open `item` in the browser; the message to show, which explains an item with no link. */
export function openItem(item: Pick<Ranked, "key" | "url">, open: (url: string) => void = openBrowser): string {
  if (!item.url) {
    return `${item.key} has no link: set project-management.url in overbridge.yml`;
  }

  open(item.url);

  return "";
}

/** The state of the Tickets pane, which the module's functions below read and move. */
interface Pane {
  cache: WorklistCache;
  view: WorkView;
  selected: number;
  offset: number;
  message: string;
  busy: boolean;
  /** The item waiting for a repo choice, when it can be started in more than one. */
  picking: Ranked | undefined;
  /** The `/` filter; while `typing`, keys edit it instead of moving. */
  filter: string;
  typing: boolean;
  /** The item whose detail view is open. */
  detail: Ranked | undefined;
  /** Read once per refreshed list, since each read runs git in every repo the list names. */
  classes: { at: number; classOf: ClassOf } | undefined;
  /** The column sort `s`, `<`/`>` and `S` choose; none keeps the ranked order. It lasts as long as the pane, as in Stats. */
  sort: SortState | undefined;
  decorated: ListDecorated | undefined;
  /** When the last refresh started, so a failing one waits a full interval before the next try. */
  refreshStartedAtMs: number;
  readonly frozen: ReturnType<typeof createFrozenController>;
  /** The root config's `bindings`: read at start, then only when the file changed. */
  readonly bindings: ReturnType<typeof bindingSource>;
  /** The decorators of the Tickets list: with none naming it, a turn returns at once and nothing is gathered or run. */
  readonly decorate: ReturnType<typeof listDecorateReader>;
  readonly keys: ReturnType<typeof createBindingController>;
}

function classOf(p: Pane): ClassOf {
  if (p.classes?.at !== p.cache.at) {
    p.classes = { at: p.cache.at, classOf: loadClassOf(p.cache.rows) };
  }

  return p.classes.classOf;
}

const everything = (p: Pane) => rank(p.cache.rows, classOf(p));
const ranked = (p: Pane) => sortRows(filterRanked(everything(p), p.filter), SORT_COLUMNS, p.sort);

/** One decorate turn; whether what the rows show changed, so a redraw is worth it. */
function decorTurn(p: Pane): boolean {
  const before = decorSignature(p.decorated);
  p.decorated = p.decorate(() => {
    const input = ticketsInput(everything(p));

    return { input, key: ticketsKey(input) };
  });

  return decorSignature(p.decorated) !== before;
}

/** A ticket as a binding sees it: found again by its link once the list moved, its holder looked up only when it runs. */
const bindingRow = (r: Ranked): BindingRow => ({ id: r.url || r.key, target: () => ticketTarget(r, workspaceForItem(claimedBranches(), r.id, rowRepos(r))) });

/** Show what a binding key or prompt input did; an open prompt draws itself. */
function showStep(p: Pane, step: BindingStep): void {
  if (step.kind === "note") p.message = step.error && step.message ? `error: ${step.message}` : step.message;
  else if (step.kind === "started") p.message = `${step.label}…`;
}

function newPane(): Pane {
  const bindings = bindingSource();

  const pane: Pane = {
    cache: readWorklist(),
    view: WorkView.Tickets,
    selected: 0,
    offset: 0,
    message: "",
    busy: false,
    picking: undefined,
    filter: "",
    typing: false,
    detail: undefined,
    classes: undefined,
    sort: undefined,
    decorated: undefined,
    refreshStartedAtMs: 0,
    frozen: createFrozenController(),
    bindings,
    decorate: listDecorateReader("tickets"),
    keys: createBindingController({
      pane: "tickets",
      source: bindings,
      run: (b, target, input) => runBinding(b, target, input),
      rowById: (id) => {
        const r = everything(pane).find((x) => (x.url || x.key) === id);

        return r ? bindingRow(r) : undefined;
      },
      settled: (outcome) => {
        pane.message = outcome.ok ? outcome.message : `error: ${outcome.message}`;
        // re-read the list so a change the binding made shows
        pane.cache = readWorklist();
        draw(pane);
      },
      noun: "ticket",
    }),
  };

  return pane;
}

/** The pane's own line under the list: the filter or prompt being typed, else its message with a decorator's failure and the spinner. */
function paneMessage(p: Pane, width: number): string {
  const typed = p.keys.promptText();
  // a long prompt keeps its end, and so its cursor, on screen
  const shown = p.typing ? `/${p.filter}▏` : typed ? fitTail(typed, width - 4) : "";
  // a decorator that failed says so where the legend is, unless the pane has something of its own to say
  const said = p.message || (p.decorated?.error ? `error: ${p.decorated.error}` : "");

  return shown || (p.busy ? `${spinner(Date.now())} ${said}` : said);
}

function draw(p: Pane): void {
  const list = ranked(p);
  const height = process.stdout.rows ?? 24;
  const width = process.stdout.columns ?? 80;
  const body = Math.max(1, height - CHROME);
  p.selected = Math.min(p.selected, Math.max(0, list.length - 1));

  if (p.selected < p.offset) p.offset = p.selected;

  if (p.selected >= p.offset + body) p.offset = p.selected - body + 1;
  let rows: string[];

  if (p.view === WorkView.Frozen) rows = p.frozen.lines(height, width);
  else if (p.detail) rows = renderDetail(p.detail, everything(p), height, width, p.message);
  else rows = renderWorklist(list, { selected: p.selected, offset: p.offset, height, width, message: paneMessage(p, width), notes: p.cache.notes, filter: p.filter, now: Date.now(), silenced: silencedSet(list), bound: p.keys.legend(), sort: p.sort, decor: p.decorated?.decor });
  process.stdout.write(frame(rows, height, width));
}

function refresh(p: Pane, force = false): void {
  if (p.busy) return;
  p.busy = true;
  p.refreshStartedAtMs = Date.now();
  p.message = "refreshing…";
  draw(p);
  void refreshWorklistAny({ force }).then((result) => {
    p.cache = readWorklist();
    decorTurn(p);
    p.message = result.ok ? mentionScanError() : `error: ${result.error}`;
    p.busy = false;
    p.message ||= spawnMentionRefresh();
    // a bindings block that would not load says so after a refresh, as it does on an unbound key
    const fault = p.bindings.fault();

    if (!p.message && fault) p.message = `error: ${fault}`;
    draw(p);
  });
}

function quit(): void {
  process.stdout.write(LEAVE_SCREEN);
  process.stdin.setRawMode?.(false);
  process.exit(0);
}

async function startIn(p: Pane, repo: string, item: Ranked): Promise<void> {
  p.message = `starting ${item.key} in ${repo}…`;
  draw(p);
  const footer = await runStart(repo, item.id);
  p.message = footer.kind === FooterKind.Error ? `error: ${footer.message}` : `started ${item.key} in ${repo}`;
}

/** Start `item` in its one repo, or ask which of several. */
async function beginStart(p: Pane, item: Ranked): Promise<void> {
  const repos = rowRepos(item);

  if (repos.length === 1) {
    await startIn(p, repos[0]!, item);
  } else {
    p.picking = item;
    p.message = repoPrompt(item.key, repos);
  }
}

function frozenKey(p: Pane, key: string): void {
  const action = resolve(Keyset.frozen, key);

  if (action === Action.Quit) quit();
  else if (action === Action.View) p.view = WorkView.Tickets;
  else p.frozen.key(key, () => draw(p));
}

function typeKey(p: Pane, key: string): void {
  if (key === "enter") p.typing = false;
  else if (key === "escape" || key === "ctrl-c") {
    p.typing = false;
    p.filter = "";
  } else if (key === "\x7f" || key === "\b") p.filter = p.filter.slice(0, -1);
  else if ([...key].length === 1) p.filter += key;
  p.selected = 0;
  p.offset = 0;
}

async function detailKey(p: Pane, detail: Ranked, key: string): Promise<void> {
  const action = resolve(Keyset.worklistDetail, key);

  if (action === Action.Back || key === "enter") p.detail = undefined;
  else if (action === Action.Quit) quit();
  else if (action === Action.Open) p.message = openItem(detail);
  else if (action === Action.New) {
    p.detail = undefined;
    await beginStart(p, detail);
  }
}

async function pickKey(p: Pane, item: Ranked, key: string): Promise<void> {
  const repo = pickRepo(key, item.repos ?? []);

  if (repo) {
    p.picking = undefined;
    await startIn(p, repo, item);
  } else if (key === "escape" || key === "q" || key === "ctrl-c") {
    p.picking = undefined;
    p.message = "";
  }
}

const MOVES: ReadonlySet<Action | undefined> = new Set([Action.Down, Action.Up, Action.Top, Action.Bottom]);
const SORTS: ReadonlySet<Action | undefined> = new Set([Action.Sort, Action.SortNext, Action.SortPrev, Action.SortDir]);

/** The list's keys that need no row: movement, view, refresh, filter and sort. False when `action` is none of them. */
function listNav(p: Pane, action: Action | undefined, list: readonly Ranked[]): boolean {
  if (action === Action.Quit) quit();
  else if (action !== undefined && MOVES.has(action)) p.selected = moveSelection(action, p.selected, list.length);
  else if (action === Action.View) {
    p.view = WorkView.Frozen;
    p.message = "";
    p.frozen.reload();
  } else if (action === Action.Refresh) {
    p.keys.reload();
    refresh(p, true);
  } else if (action === Action.Filter) p.typing = true;
  else if (action !== undefined && SORTS.has(action)) ({ sort: p.sort, selected: p.selected } = resortTickets(filterRanked(everything(p), p.filter), p.sort, action, p.selected));
  else return false;

  return true;
}

async function listKey(p: Pane, key: string): Promise<void> {
  const list = ranked(p);
  const chosen = list[p.selected];
  const action = resolve(Keyset.worklist, key);

  if (listNav(p, action, list)) return;

  if (action === Action.Silence && chosen) p.message = toggleMessage(chosen, chosen.key);
  else if (action === Action.Open && chosen) p.message = openItem(chosen);
  else if (key === "escape" && p.filter) p.filter = "";
  else if ((action === Action.Enter || action === Action.In) && chosen) {
    p.detail = chosen;
    p.message = "";
  } else if (action === Action.New && chosen) await beginStart(p, chosen);
  // a key the pane does not bind may be a binding: one runs at a time, and a prompt keeps the ticket it opened on
  else if (action === undefined) showStep(p, p.keys.press(key, chosen ? bindingRow(chosen) : undefined));
}

/** Route one key to the view that has the pane's focus. */
async function dispatchKey(p: Pane, key: string): Promise<void> {
  if (p.view === WorkView.Frozen) return frozenKey(p, key);

  if (p.typing) return typeKey(p, key);

  if (p.detail) return detailKey(p, p.detail, key);

  if (p.picking) return pickKey(p, p.picking, key);

  return listKey(p, key);
}

async function onData(p: Pane, data: string): Promise<void> {
  const inputs = decodeInput(data);

  for (const [i, input] of inputs.entries()) {
    if (input.kind !== "key") continue;

    // an open prompt takes the rest of the chunk, so q, digits and the tail of a paste are typed, never pane keys
    if (p.keys.prompt()) {
      showStep(p, p.keys.feed(inputs.slice(i)));
      break;
    }

    await dispatchKey(p, input.key);
  }

  draw(p);
}

function wireTimers(p: Pane): void {
  onResize(process.stdout, () => draw(p));
  setInterval(() => {
    if (Date.now() - Math.max(p.cache.at, p.refreshStartedAtMs) >= WORKLIST_REFRESH_MS) refresh(p);

    // a decorator's run lands on a later turn: redraw once its rows do
    if (decorTurn(p)) draw(p);
  }, 1000);

  const pickUp = () => {
    p.cache = readWorklist().at > p.cache.at ? readWorklist() : p.cache;
    decorTurn(p);
    draw(p);
  };

  // the server says when the list was rebuilt, so the pane shows it at once; the 5 s read stays as the fallback
  subscribeEvents({
    onChange: (key) => {
      if (key === "worklist") pickUp();
    },
    onConnection: (up) => {
      if (up) pickUp();
    },
  });
  setInterval(pickUp, 5000);

  // a freeze or thaw from anywhere changes state, and ages move, so the frozen view re-reads on both
  const reloadFrozen = () => {
    if (p.view !== WorkView.Frozen) return;
    p.frozen.reload();
    draw(p);
  };

  watchState(reloadFrozen);
  setInterval(reloadFrozen, FROZEN_REFRESH_MS);
  // a spinner turns on every item in progress, so the pane redraws on a short tick while one is listed
  setInterval(() => {
    if (p.view === WorkView.Tickets && !p.detail && (p.busy || workAnimated(ranked(p)))) draw(p);
  }, 200);
}

/** `overbridge worklist`: the @work tab's pane, the Tickets list with the frozen workspaces as its second view. */
export async function worklistPane() {
  const p = newPane();

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (data: string) => onData(p, data));
  wireTimers(p);
  decorTurn(p);
  draw(p);

  if (p.cache.at === 0) refresh(p);
  await new Promise(() => {});
}
