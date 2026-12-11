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
import { entriesOf, keyOfRow, renderCategories, renderTurns, rowsOf, selectedIndex, stepTurns, targetOf, topFor, HEADER_ROWS, wantedRows as wantedRowsFor, type TurnEntry, type TurnsKey, type TurnsState } from "./turns";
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

export async function turnsPane(ws: string): Promise<void> {
  guardPane("turns");

  if (!process.stdin.isTTY || !process.stdout.isTTY) throw new Error("overbridge turns needs a terminal");

  const meta = metaDir();
  const painter = createPanePainter();
  const mux = defaultMux();
  let entries: TurnEntry[] = [];
  let state: TurnsState = { sel: undefined, expanded: new Set() };
  let top = 0;
  let note: string | undefined;
  let signature = "";
  /** The cursor is on the newest turn: a new turn takes it, so the panel keeps following the agent. */
  let followNewest = true;
  let appliedFile: string | undefined;
  /** The "Turn categories" panel is showing in place of the turn list. */
  let categories = false;

  const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 12 });
  const rows = () => rowsOf(entries, state.expanded);

  /** Point the diff column at the selection. */
  const apply = () => {
    const target = targetOf(rows(), state.sel, entries);

    if (!target) return;

    const view = readDiffView(meta, ws) ?? DEFAULT_VIEW;
    const next: DiffView = { scope: "turn", mode: view.mode, relaxed: view.relaxed };

    if (target.at !== undefined) next.at = target.at;

    if (!sameView(view, next)) writeDiffView(meta, ws, next);

    if (target.file) {
      const path = join(wsDir(ws), target.file.repo, target.file.path);

      if (path !== appliedFile) writeFocus(meta, ws, path);
      appliedFile = path;
    } else appliedFile = undefined;
  };

  const load = () => {
    const ring = readTurnRing(meta, ws);
    const since = ring[0]?.at ?? Date.now();

    entries = entriesOf(ring, historyStore().read(ws, since), Date.now());

    // a file row of the newest turn stays selected while the turn runs; a newer turn takes the cursor
    if (followNewest && entries[0] && state.sel?.at !== entries[0].at) state = { ...state, sel: { at: entries[0].at } };
  };

  const ownPane = mux.ownPaneId();
  let wantedRows: number | undefined;
  /** Wipe the screen on the next frame: tmux keeps old cells where a pane grows. */
  let wipe = false;

  /** Ask for the rows the list needs; `fitHeights` sets the height and Claude below keeps the rest. */
  const wantRows = (want: number) => {
    if (!ownPane || want === wantedRows) return;

    // remembered only once it took, so a call that could not (no client attached yet) is made again by the next draw
    if (mux.setPaneRows(ownPane, want) && mux.fitHeights()) wantedRows = want;
  };

  const draw = () => {
    const { cols, rows: height } = size();
    const all = rows();

    wantRows(categories ? TURNS_MAX_ROWS : wantedRowsFor(entries.length ? all.length : 1));
    const body = Math.max(1, height - HEADER_ROWS - 1);

    top = topFor(selectedIndex(all, state.sel), top, body, all.length);

    const lines = categories && entries.length ? renderCategories(entries, cols, height) : entries.length ? renderTurns(all, state, cols, height, top, note) : ["", `  no turns yet: they appear once the agent has been prompted`];

    painter.paint((wipe ? "\x1b[2J" : "") + frame(lines, height, cols));
    wipe = false;
  };

  const poll = () => {
    if (!isFocused(ws, readView())) return;

    const next = `${mtime(turnRingPath(meta, ws))}:${mtime(historyFile(ws))}:${entries.some((t) => t.running) ? Math.floor(Date.now() / 1000) : 0}`;

    if (next === signature) return;

    signature = next;
    load();
    draw();
  };

  const selected = () => {
    const row = rows()[selectedIndex(rows(), state.sel)];

    return row ? { turn: row.turn, file: row.kind === "file" ? row.file : undefined } : undefined;
  };

  const press = async (key: string) => {
    if (key === "t") {
      categories = !categories;

      return;
    }

    if (categories) return;

    const action = KEYS.get(key) ?? (key === "enter" ? "toggle" : undefined);

    if (action) {
      const row = rows()[selectedIndex(rows(), state.sel)];

      // Enter on a file row (re)points the diff at it; on a turn it expands
      state = key === "enter" && row?.kind === "file" ? state : stepTurns(state, rows(), action);
      followNewest = (targetOf(rows(), state.sel, entries)?.at ?? undefined) === undefined;
      note = undefined;
      apply();
    } else if (key === "e" || key === "o") {
      const pick = selected();

      if (pick) note = await openInEditor(ws, pick.turn, pick.file);
    } else if (key === "d") {
      note = openDiffOverlay(ws) ?? undefined;
    } else if (key === "f") {
      const pane = findPane(mux.listPanes(), ws, "diff");

      if (pane) mux.focusPane(pane.id);
    } else if (key === "m" || key === "c") {
      const view = readDiffView(meta, ws) ?? DEFAULT_VIEW;

      writeDiffView(meta, ws, toggled(view, key === "m" ? "mode" : "context"));
    }
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode(true);
  process.stdin.resume();

  const handle = async (inputs: ReturnType<typeof decodeInput>) => {
    for (const input of inputs) {
      if (input.kind === "click" && categories) continue;

      if (input.kind === "click") {
        const at = top + input.row - HEADER_ROWS;
        const all = rows();

        if (at >= 0 && at < all.length && all[at]!.kind !== "detail") {
          state = { ...state, sel: keyOfRow(all[at]!) };
          followNewest = targetOf(all, state.sel, entries)?.at === undefined;
          apply();
        }

        continue;
      }

      await press(input.key);
    }
  };

  // a failure shows in the footer: an unhandled rejection would skip the redraw and leave the key looking dead
  process.stdin.on("data", (buf: Buffer) => {
    void (async () => {
      try {
        await handle(decodeInput(buf.toString()));
      } catch (e) {
        note = `failed: ${e instanceof Error ? e.message : String(e)}`;
      }

      draw();
    })();
  });
  onResize(process.stdout, draw, () => {
    painter.invalidate();
    wipe = true;
  });

  load();
  apply();
  draw();
  setInterval(poll, POLL_MS);

  // the pane runs until its tab closes
  await new Promise<never>(() => {});

  process.stdout.write(LEAVE_SCREEN);
}

