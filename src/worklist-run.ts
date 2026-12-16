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

/**
 * The panel as screen rows: a table of ranked items with the selected row inverted, then the selected
 * row's reasons and a legend. `decor` (the decorators of the Tickets list) adds columns before the title and badges after
 * it, by item key. Pure, so it is snapshot-tested.
 */
export function renderWorklist(list: Ranked[], selected: number, offset: number, height: number, width: number, message = "", notes: string[] = [], filter = "", now = Date.now(), silenced: ReadonlySet<string> = new Set(), bound = "", sort?: SortState, decor?: ListDecor): string[] {
  const inner = width - 4;
  const body = Math.max(1, height - CHROME);
  // only Jira sets an epic, so a list without one keeps the width for titles
  // the epic column shows only when the title still gets MIN_TITLE_WIDTH columns beside it
  const hasEpic = list.some((r) => r.epic) && inner >= ROW_PREFIX_WIDTH + EPIC_WIDTH + 1 + MIN_TITLE_WIDTH;
  const epicColumn = (text: string) => (hasEpic ? `${fit(text, EPIC_WIDTH)} ` : "");
  // a decorator's columns take what the title can spare beyond MIN_TITLE_WIDTH, the last ones giving way first
  const fields = fieldColumns(decor, inner - ROW_PREFIX_WIDTH - (hasEpic ? EPIC_WIDTH + 1 : 0), MIN_TITLE_WIDTH);
  // no sort leaves every cell as it was; a sorted column gets ▲/▼ in its padding (markCell keeps the widths)
  const mark = (label: string, padded: string, id: string, last = false) => markCell(padded, label, sort, id, last);
  const header = `${"".padEnd(2)} ${mark("#", "#".padEnd(3), "rank")} ${mark("ready", "ready".padEnd(5), "ready")} ${mark("stream", "stream".padEnd(6), "stream")} ${mark("item", "item".padEnd(14), "item")} ${hasEpic ? `${mark("epic", fit("epic", EPIC_WIDTH), "epic")} ` : ""}${fieldHeader(fields)}${mark("title", "title", "title", true)}`;
  const by = sortTitle(sort, SORT_COLUMNS);
  const rows: string[] = [boxTop(by ? `Tickets · ${by}` : "Tickets", width), boxRow(dim(fit(header, inner)))];
  const visible = list.slice(offset, offset + body);

  for (const [i, r] of visible.entries()) {
    const glyph = statusGlyph(r, now);
    const icon = cell(glyph.icon, 2);
    const extra = decor?.rows.get(r.key);
    const before = `${icon} ${String(r.rank).padEnd(3)} ${readyLabel(r).padEnd(5)} ${`s${r.stream}`.padEnd(6)} ${r.key.slice(0, 14).padEnd(14)} ${epicColumn(epicCell(r))}${fieldCells(fields, extra)}`;
    const title = silencedTitle(stripControl(r.title), silenced.has(r.url));

    if (!extra?.badges.length) {
      const text = fit(`${before}${title}`, inner);
      rows.push(boxRow(offset + i === selected ? inverse(text) : silenced.has(r.url) ? dim(text) : colorize(text, glyph.color)));
      continue;
    }

    // a row with badges keeps them after its title, each in its own colour unless the row is selected or silenced
    const head = fit(before, Math.min(inner, textWidth(before)));
    const titled = titleCell(title, extra.badges, Math.max(0, inner - textWidth(head)));
    const plain = `${head}${plainCell(titled)}`;
    rows.push(boxRow(offset + i === selected ? inverse(plain) : silenced.has(r.url) ? dim(plain) : `${colorize(`${head}${titled.title}`, glyph.color)}${paintedTail(titled)}`));
  }

  for (let i = visible.length; i < body; i++) rows.push(boxRow(list.length === 0 && i === 0 ? dim(fit(filter ? `nothing matches /${filter}` : "nothing assigned to you", inner)) : fit("", inner)));
  const chosen = list[selected];
  rows.push(boxRow(fit(chosen ? `why: ${chosen.reasons.join(", ")}` : "", inner)));
  const shown = message || (notes[0] ? `error: ${notes[0]}${notes.length > 1 ? ` (+${notes.length - 1} more)` : ""}; showing the last good list` : "");
  const status = shown.startsWith("error: ") ? colorize(fit(shown, inner), "red") : shown ? bold(fit(shown, inner)) : dim(fit(bound ? `${LIST_LEGEND}   ${bound}` : LIST_LEGEND, inner));
  rows.push(boxRow(status));
  rows.push(boxBottom(width, filter ? `${list.length} match /${filter}` : `${list.length} open`));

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

/** `overbridge worklist`: the @work tab's pane, the Tickets list with the frozen workspaces as its second view. */
export async function worklistPane() {
  let cache = readWorklist();
  let view: WorkView = WorkView.Tickets;
  const frozen = createFrozenController();
  let selected = 0;
  let offset = 0;
  let message = "";
  let busy = false;
  /** The item waiting for a repo choice, when it can be started in more than one. */
  let picking: Ranked | undefined;
  /** The `/` filter; while `typing`, keys edit it instead of moving. */
  let filter = "";
  let typing = false;
  /** The item whose detail view is open. */
  let detail: Ranked | undefined;
  /** Read once per refreshed list, since each read runs git in every repo the list names. */
  let classes: { at: number; classOf: ClassOf } | undefined;
  /** The root config's `bindings`: read at start, then only when the file changed. */
  const bindings = bindingSource();
  /** The column sort `s`, `<`/`>` and `S` choose; none keeps the ranked order. It lasts as long as the pane, as in Stats. */
  let sort: SortState | undefined;

  const classOf = () => {
    if (classes?.at !== cache.at) {
      classes = { at: cache.at, classOf: loadClassOf(cache.rows) };
    }

    return classes.classOf;
  };

  const everything = () => rank(cache.rows, classOf());
  const ranked = () => sortRows(filterRanked(everything(), filter), SORT_COLUMNS, sort);

  /** The decorators of the Tickets list: with none naming it, a turn returns at once and nothing is gathered or run. */
  const decorate = listDecorateReader("tickets");
  let decorated: ListDecorated | undefined;

  /** One decorate turn; whether what the rows show changed, so a redraw is worth it. */
  const decorTurn = (): boolean => {
    const before = decorSignature(decorated);
    decorated = decorate(() => {
      const input = ticketsInput(everything());

      return { input, key: ticketsKey(input) };
    });

    return decorSignature(decorated) !== before;
  };

  /** A ticket as a binding sees it: found again by its link once the list moved, its holder looked up only when it runs. */
  const ticketRow = (r: Ranked): BindingRow => ({ id: r.url || r.key, target: () => ticketTarget(r, workspaceForItem(claimedBranches(), r.id, rowRepos(r))) });

  const keys = createBindingController({
    pane: "tickets",
    source: bindings,
    run: (b, target, input) => runBinding(b, target, input),
    rowById: (id) => {
      const r = everything().find((x) => (x.url || x.key) === id);

      return r ? ticketRow(r) : undefined;
    },
    settled: (outcome) => {
      message = outcome.ok ? outcome.message : `error: ${outcome.message}`;
      // re-read the list so a change the binding made shows
      cache = readWorklist();
      draw();
    },
    noun: "ticket",
  });

  /** Show what a binding key or prompt input did; an open prompt draws itself. */
  const showStep = (step: BindingStep) => {
    if (step.kind === "note") message = step.error && step.message ? `error: ${step.message}` : step.message;
    else if (step.kind === "started") message = `${step.label}…`;
  };

  const draw = () => {
    const list = ranked();
    const height = process.stdout.rows ?? 24;
    selected = Math.min(selected, Math.max(0, list.length - 1));
    const body = Math.max(1, height - CHROME);

    if (selected < offset) offset = selected;

    if (selected >= offset + body) offset = selected - body + 1;
    const width = process.stdout.columns ?? 80;
    const typed = keys.promptText();
    // a long prompt keeps its end, and so its cursor, on screen
    const shown = typing ? `/${filter}▏` : typed ? fitTail(typed, width - 4) : "";
    // a decorator that failed says so where the legend is, unless the pane has something of its own to say
    const said = message || (decorated?.error ? `error: ${decorated.error}` : "");
    const rows = view === WorkView.Frozen ? frozen.lines(height, width) : detail ? renderDetail(detail, everything(), height, width, message) : renderWorklist(list, selected, offset, height, width, shown || (busy ? `${spinner(Date.now())} ${said}` : said), cache.notes, filter, Date.now(), silencedSet(list), keys.legend(), sort, decorated?.decor);
    process.stdout.write(frame(rows, height, width));
  };

  /** When the last refresh started, so a failing one waits a full interval before the next try. */
  let refreshStartedAtMs = 0;

  const refresh = (force = false) => {
    if (busy) return;
    busy = true;
    refreshStartedAtMs = Date.now();
    message = "refreshing…";
    draw();
    void refreshWorklistAny({ force }).then((result) => {
      cache = readWorklist();
      decorTurn();
      message = result.ok ? mentionScanError() : `error: ${result.error}`;
      busy = false;
      message ||= spawnMentionRefresh();
      // a bindings block that would not load says so after a refresh, as it does on an unbound key
      const fault = bindings.fault();

      if (!message && fault) message = `error: ${fault}`;
      draw();
    });
  };

  const quit = () => {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
    process.exit(0);
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");

  const startIn = async (repo: string, item: Ranked) => {
    message = `starting ${item.key} in ${repo}…`;
    draw();
    const footer = await runStart(repo, item.id);
    message = footer.kind === FooterKind.Error ? `error: ${footer.message}` : `started ${item.key} in ${repo}`;
  };

  process.stdin.on("data", async (data: string) => {
    const inputs = decodeInput(data);

    for (const [i, input] of inputs.entries()) {
      if (input.kind !== "key") continue;
      const list = ranked();
      const chosen = list[selected];

      // an open prompt takes the rest of the chunk, so q, digits and the tail of a paste are typed, never pane keys
      if (keys.prompt()) {
        showStep(keys.feed(inputs.slice(i)));
        break;
      }

      if (view === WorkView.Frozen) {
        const action = resolve(Keyset.frozen, input.key);

        if (action === Action.Quit) quit();
        else if (action === Action.View) view = WorkView.Tickets;
        else frozen.key(input.key, draw);

        continue;
      }

      if (typing) {
        if (input.key === "enter") typing = false;
        else if (input.key === "escape" || input.key === "ctrl-c") {
          typing = false;
          filter = "";
        } else if (input.key === "\x7f" || input.key === "\b") filter = filter.slice(0, -1);
        else if ([...input.key].length === 1) filter += input.key;
        selected = 0;
        offset = 0;
        continue;
      }

      if (detail) {
        const action = resolve(Keyset.worklistDetail, input.key);

        if (action === Action.Back || input.key === "enter") detail = undefined;
        else if (action === Action.Quit) quit();
        else if (action === Action.Open) {
          message = openItem(detail);
        } else if (action === Action.New) {
          const item = detail;
          const repos = rowRepos(item);
          detail = undefined;

          if (repos.length === 1) await startIn(repos[0]!, item);
          else {
            picking = item;
            message = repoPrompt(item.key, repos);
          }
        }

        continue;
      }

      if (picking) {
        const item = picking;
        const repo = pickRepo(input.key, item.repos ?? []);

        if (repo) {
          picking = undefined;
          await startIn(repo, item);
        } else if (input.key === "escape" || input.key === "q" || input.key === "ctrl-c") {
          picking = undefined;
          message = "";
        }

        continue;
      }

      const action = resolve(Keyset.worklist, input.key);

      if (action === Action.Quit) quit();
      else if (action === Action.Down || action === Action.Up || action === Action.Top || action === Action.Bottom) selected = moveSelection(action, selected, list.length);
      else if (action === Action.View) {
        view = WorkView.Frozen;
        message = "";
        frozen.reload();
      } else if (action === Action.Refresh) {
        keys.reload();
        refresh(true);
      } else if (action === Action.Silence && chosen) message = toggleMessage(chosen, chosen.key);
      else if (action === Action.Open && chosen) {
        message = openItem(chosen);
      } else if (action === Action.Filter) typing = true;
      else if (action === Action.Sort || action === Action.SortNext || action === Action.SortPrev || action === Action.SortDir) {
        ({ sort, selected } = resortTickets(filterRanked(everything(), filter), sort, action, selected));
      } else if (input.key === "escape" && filter) filter = "";
      else if ((action === Action.Enter || action === Action.In) && chosen) {
        detail = chosen;
        message = "";
      } else if (action === Action.New && chosen) {
        const item = chosen;
        const repos = rowRepos(item);

        if (repos.length === 1) {
          await startIn(repos[0]!, item);
        } else {
          picking = item;
          message = repoPrompt(item.key, repos);
        }
      } else if (action === undefined) {
        // a key the pane does not bind may be a binding: one runs at a time, and a prompt keeps the ticket it opened on
        showStep(keys.press(input.key, chosen ? ticketRow(chosen) : undefined));
      }
    }

    draw();
  });
  onResize(process.stdout, draw);
  setInterval(() => {
    if (Date.now() - Math.max(cache.at, refreshStartedAtMs) >= WORKLIST_REFRESH_MS) refresh();

    // a decorator's run lands on a later turn: redraw once its rows do
    if (decorTurn()) draw();
  }, 1000);

  const pickUp = () => {
    cache = readWorklist().at > cache.at ? readWorklist() : cache;
    decorTurn();
    draw();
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
    if (view !== WorkView.Frozen) return;
    frozen.reload();
    draw();
  };

  watchState(reloadFrozen);
  setInterval(reloadFrozen, FROZEN_REFRESH_MS);
  // a spinner turns on every item in progress, so the pane redraws on a short tick while one is listed
  setInterval(() => {
    if (view === WorkView.Tickets && !detail && (busy || workAnimated(ranked()))) draw();
  }, 200);
  decorTurn();
  draw();

  if (cache.at === 0) refresh();
  await new Promise(() => {});
}
