/**
 * `overbridge turns`: the turns panel above Claude on a workspace tab. One row per turn (newest first); moving the cursor points the
 * tab's diff column at that turn (`diff-view`'s `at`, whose diffs the hook cached when the turn stopped), space expands a turn into
 * its details and files, and keys open the turn in the editor or the diff overlay. The model is `turns.ts`; this is the tty loop.
 */
import { existsSync, mkdirSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join } from "node:path";
import { bounded } from "./bounded";
import { writeFocus } from "./diff-focus";
import { DEFAULT_VIEW, readDiffView, sameView, toggled, writeDiffView, type DiffView } from "./diff-view";
import { onResize } from "./frame-budget";
import { historyFile, historyStore } from "./history";
import { defaultMux } from "./mux";
import { isFocused, readView } from "./mux-view";
import { createPanePainter, guardPane } from "./pane-paint";
import { TURNS_MAX_ROWS } from "./pane-widths";
import { findPane, openDiffOverlay } from "./panes";
import { ensureWsTmp, metaDir, worktreePath, wsDir } from "./paths";
import { loadRepoConfig } from "./project-config";
import { getWorkspace, readState } from "./state";
import { ENTER_SCREEN, LEAVE_SCREEN, decodeInput, frame } from "./term";
import { ALT_COMMANDS, editorFromEnv, editorIde, IDE_COMMANDS } from "./top";
import { folderFor, landingFor, launchesFor, type Editor, type EditorKind } from "./turn-editor";
import { readTurnRing, turnRingPath } from "./turn-snapshot";
import { entriesOf, keyOfRow, renderCategories, renderTurns, rowsOf, selectedIndex, stepTurns, targetOf, topFor, HEADER_ROWS, wantedRows as wantedRowsFor, type Row, type TurnEntry, type TurnsKey, type TurnsState } from "./turns";
import { run, spawnCwd } from "./util";

const POLL_MS = 1_000;

/** How long an editor command may take to hand off to its running instance before the next one starts. */
const EDITOR_HANDOFF_MS = 5_000;

const KEYS = new Map<string, TurnsKey>([["j", "down"], ["down", "down"], ["k", "up"], ["up", "up"], ["g", "top"], ["G", "bottom"], [" ", "toggle"], ["l", "expand"], ["h", "collapse"]]);

const KIND_OF_HEAD = new Map<string, EditorKind>([["code", "vscode"], ["codium", "vscode"], ["zed", "zed"], ["zeditor", "zed"], ["webstorm", "webstorm"]]);

/** The editor the tab's top panel launches: the repos' `ide`, else `$OVERBRIDGE_IDE` / `$EDITOR`. */
export function editorFor(ws: string, env: NodeJS.ProcessEnv = process.env): Editor | undefined {
  let ide: ReturnType<typeof editorIde>;

  for (const repo of Object.keys(getWorkspace(readState(), ws).repos)) {
    try {
      ide ??= editorIde(loadRepoConfig(worktreePath(ws, repo), repo).ide);
    } catch {
      // a repo whose config does not load leaves the choice to the others
    }
  }

  const found = ide ? { cmd: [IDE_COMMANDS[ide]] } : editorFromEnv(env.OVERBRIDGE_IDE?.trim() || env.EDITOR?.trim() || undefined);

  if (!found) return undefined;

  const head = found.cmd[0]!;
  const alt = ALT_COMMANDS[head];
  const cmd = !Bun.which(head) && alt && Bun.which(alt) ? [alt, ...found.cmd.slice(1)] : found.cmd;

  return { kind: KIND_OF_HEAD.get(basename(cmd[0]!)) ?? "other", cmd };
}

/** The file as the turn found it, written under the workspace's scratch folder for the editor's diff; undefined when the turn created it. */
function startCopy(ws: string, turn: TurnEntry, repo: string, path: string, start: string | undefined): string | undefined {
  if (!start) return undefined;

  const blob = run(["git", "-C", join(wsDir(ws), repo), "show", `${start}:${path}`], { timeoutMs: 10_000 });

  if (!blob.ok) return undefined;

  const dir = join(ensureWsTmp(ws), "turn-start");
  const name = basename(path);
  const ext = extname(name);
  const out = join(dir, `${name.slice(0, name.length - ext.length)}.turn-${turn.at}${ext}`);

  mkdirSync(dirname(out), { recursive: true });
  // `git show` output is trimmed by run(); the diff only needs the lines
  writeFileSync(out, `${blob.stdout}\n`);

  return out;
}

/** Open `turn` in the editor: the repo it mostly touched (else the folder of all of them), on a file it edited, with the diff against the turn's start when the editor can show one. Resolves to a note for the footer. */
export async function openInEditor(ws: string, turn: TurnEntry, picked: { repo: string; path: string } | undefined): Promise<string> {
  const editor = editorFor(ws);

  if (!editor) return "no editor: set `ide` in overbridge.yml or $EDITOR";

  const { dir, repo } = folderFor(turn, wsDir(ws));
  const abs = (f: { repo: string; path: string }) => join(wsDir(ws), f.repo, f.path);
  const file = landingFor(turn, repo, picked ? turn.files.find((f) => f.repo === picked.repo && f.path === picked.path) : undefined, (f) => existsSync(abs(f)));
  const start = file ? readTurnRing(metaDir(), ws).find((t) => t.at === turn.at)?.start[file.repo] : undefined;
  const old = file ? startCopy(ws, turn, file.repo, file.path, start) : undefined;
  const launches = launchesFor(editor, dir, file ? abs(file) : undefined, old);

  for (const [i, launch] of launches.entries()) {
    try {
      const child = Bun.spawn({ cmd: launch.cmd, cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

      // the diff goes to the window the folder opened in, so the folder's command has to have handed off first
      if (i < launches.length - 1) await bounded(child, EDITOR_HANDOFF_MS);
      else child.unref();
    } catch {
      return `${launch.cmd[0]} is not installed`;
    }
  }

  return `opened ${repo ?? basename(dir)}${file ? ` on ${file.path}` : ""}${old ? " with the turn's diff" : ""}`;
}

const mtime = (path: string) => {
  try {
    return statSync(path).mtimeMs;
  } catch {
    return 0;
  }
};

/** The running pane: what it shows, where the cursor is and what it asked the terminal for. */
class TurnsApp {
  private readonly meta = metaDir();
  private readonly painter = createPanePainter();
  private readonly mux = defaultMux();
  private readonly ownPane = this.mux.ownPaneId();
  private entries: TurnEntry[] = [];
  private state: TurnsState = { sel: undefined, expanded: new Set() };
  private top = 0;
  private note: string | undefined;
  private signature = "";
  /** The cursor is on the newest turn: a new turn takes it, so the panel keeps following the agent. */
  private followNewest = true;
  private appliedFile: string | undefined;
  /** The "Turn categories" panel is showing in place of the turn list. */
  private categories = false;
  private wantedRows: number | undefined;
  /** Wipe the screen on the next frame: tmux keeps old cells where a pane grows. */
  private wipe = false;

  constructor(private readonly ws: string) {}

  private size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 12 });
  private rows = () => rowsOf(this.entries, this.state.expanded);

  /** Point the diff column at the selection. */
  private apply() {
    const target = targetOf(this.rows(), this.state.sel, this.entries);

    if (!target) return;

    const view = readDiffView(this.meta, this.ws) ?? DEFAULT_VIEW;
    const next: DiffView = { scope: "turn", mode: view.mode, relaxed: view.relaxed };

    if (target.at !== undefined) next.at = target.at;

    if (!sameView(view, next)) writeDiffView(this.meta, this.ws, next);

    if (target.file) {
      const path = join(wsDir(this.ws), target.file.repo, target.file.path);

      if (path !== this.appliedFile) writeFocus(this.meta, this.ws, path);
      this.appliedFile = path;
    } else this.appliedFile = undefined;
  }

  private load() {
    const ring = readTurnRing(this.meta, this.ws);
    const since = ring[0]?.at ?? Date.now();

    this.entries = entriesOf(ring, historyStore().read(this.ws, since), Date.now());

    // a file row of the newest turn stays selected while the turn runs; a newer turn takes the cursor
    const newest = this.entries[0];

    if (this.followNewest && newest && this.state.sel?.at !== newest.at) this.state = { ...this.state, sel: { at: newest.at } };
  }

  /** Ask for the rows the list needs; `fitHeights` sets the height and Claude below keeps the rest. */
  private wantRows(want: number) {
    if (!this.ownPane || want === this.wantedRows) return;

    // remembered only once it took, so a call that could not (no client attached yet) is made again by the next draw
    if (this.mux.setPaneRows(this.ownPane, want) && this.mux.fitHeights()) this.wantedRows = want;
  }

  private lines(all: readonly Row[], size: { cols: number; rows: number }): string[] {
    if (!this.entries.length) return ["", `  no turns yet: they appear once the agent has been prompted`];

    if (this.categories) return renderCategories(this.entries, size.cols, size.rows);

    return renderTurns(all, this.state, { width: size.cols, height: size.rows }, this.top, this.note);
  }

  private draw = () => {
    const size = this.size();
    const all = this.rows();

    this.wantRows(this.categories ? TURNS_MAX_ROWS : wantedRowsFor(this.entries.length ? all.length : 1));
    const body = Math.max(1, size.rows - HEADER_ROWS - 1);

    this.top = topFor(selectedIndex(all, this.state.sel), this.top, body, all.length);

    this.painter.paint((this.wipe ? "\x1b[2J" : "") + frame(this.lines(all, size), size.rows, size.cols));
    this.wipe = false;
  };

  private poll = () => {
    if (!isFocused(this.ws, readView())) return;

    const next = `${mtime(turnRingPath(this.meta, this.ws))}:${mtime(historyFile(this.ws))}:${this.entries.some((t) => t.running) ? Math.floor(Date.now() / 1000) : 0}`;

    if (next === this.signature) return;

    this.signature = next;
    this.load();
    this.draw();
  };

  private selected() {
    const row = this.rows()[selectedIndex(this.rows(), this.state.sel)];

    return row ? { turn: row.turn, file: row.kind === "file" ? row.file : undefined } : undefined;
  }

  /** A movement or expand key: moves the cursor and points the diff at it. */
  private move(key: string, action: TurnsKey) {
    const row = this.rows()[selectedIndex(this.rows(), this.state.sel)];

    // Enter on a file row (re)points the diff at it; on a turn it expands
    this.state = key === "enter" && row?.kind === "file" ? this.state : stepTurns(this.state, this.rows(), action);
    this.followNewest = (targetOf(this.rows(), this.state.sel, this.entries)?.at ?? undefined) === undefined;
    this.note = undefined;
    this.apply();
  }

  private async press(key: string) {
    if (key === "t") {
      this.categories = !this.categories;

      return;
    }

    if (this.categories) return;

    const action = KEYS.get(key) ?? (key === "enter" ? "toggle" : undefined);

    if (action) this.move(key, action);
    else await this.pressOther(key);
  }

  private async pressOther(key: string) {
    if (key === "e" || key === "o") {
      const pick = this.selected();

      if (pick) this.note = await openInEditor(this.ws, pick.turn, pick.file);
    } else if (key === "d") {
      this.note = openDiffOverlay(this.ws) ?? undefined;
    } else if (key === "f") {
      const pane = findPane(this.mux.listPanes(), this.ws, "diff");

      if (pane) this.mux.focusPane(pane.id);
    } else if (key === "m" || key === "c") {
      const view = readDiffView(this.meta, this.ws) ?? DEFAULT_VIEW;

      writeDiffView(this.meta, this.ws, toggled(view, key === "m" ? "mode" : "context"));
    }
  }

  private click(line: number) {
    const at = this.top + line - HEADER_ROWS;
    const all = this.rows();
    const row = all[at];

    if (at < 0 || !row || row.kind === "detail") return;

    this.state = { ...this.state, sel: keyOfRow(row) };
    this.followNewest = targetOf(all, this.state.sel, this.entries)?.at === undefined;
    this.apply();
  }

  private async handle(inputs: ReturnType<typeof decodeInput>) {
    for (const input of inputs) {
      if (input.kind !== "click") await this.press(input.key);
      else if (!this.categories) this.click(input.row);
    }
  }

  async run(): Promise<void> {
    process.stdout.write(ENTER_SCREEN);
    process.stdin.setRawMode(true);
    process.stdin.resume();

    // a failure shows in the footer: an unhandled rejection would skip the redraw and leave the key looking dead
    process.stdin.on("data", (buf: Buffer) => {
      void (async () => {
        try {
          await this.handle(decodeInput(buf.toString()));
        } catch (e) {
          this.note = `failed: ${e instanceof Error ? e.message : String(e)}`;
        }

        this.draw();
      })();
    });
    onResize(process.stdout, this.draw, () => {
      this.painter.invalidate();
      this.wipe = true;
    });

    this.load();
    this.apply();
    this.draw();
    setInterval(this.poll, POLL_MS);

    // the pane runs until its tab closes
    await new Promise<never>(() => {});

    process.stdout.write(LEAVE_SCREEN);
  }
}

export async function turnsPane(ws: string): Promise<void> {
  guardPane("turns");

  if (!process.stdin.isTTY || !process.stdout.isTTY) throw new Error("overbridge turns needs a terminal");

  await new TurnsApp(ws).run();
}

