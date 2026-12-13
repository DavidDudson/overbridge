/**
 * What the targeted diff panel shows, read from the recorded edit or the turn ring. Impure and so apart from `diff-panel.ts`.
 * An edit shows only its own hunk (from the hook's record); a turn shows its start tree against its end tree (the worktree
 * while it still runs), whatever later turns did. The files come back as the viewer's own `LoadedFile`s, so the panel draws
 * with the same rows as the diff.
 */
import { dirname, join, relative } from "node:path";
import { readEdit } from "./edit-patches";
import { analyze, changes, countChangedLines, parseDiff, showsFile } from "./focused-diff";
import { loadTargets, type Loaded, type LoadedFile } from "./diff-viewer-data";
import { sgrOnly } from "./diff-viewer";
import type { PanelTarget } from "./diff-panel";
import { metaDir, worktreePath, wsDir } from "./paths";
import { readTurnRing, turnAt, worktreeTree, type RingTurn } from "./turn-snapshot";
import type { DiffTarget } from "./panes";

export interface PanelDoc extends Loaded {
  /** The header's words: what the panel shows. */
  title: string;
  /** The file a button should open in the editor or on GitHub; the first file when the panel names none. */
  path?: string;
}

/** Context lines kept round an edit's change: all the tool gave. */
const EDIT_CONTEXT = 99;

const clock = (ms: number) => new Date(ms).toTimeString().slice(0, 5);

/** One recorded turn as diff targets: each repo's start tree against its end tree (the worktree while the turn has no end yet). */
export function turnTargets(ws: string, turn: RingTurn, treeNow: (dir: string) => string | undefined = worktreeTree): DiffTarget[] {
  const out: DiffTarget[] = [];

  for (const [repo, base] of Object.entries(turn.start)) {
    const dir = worktreePath(ws, repo);
    const target = turn.end ? turn.end[repo] : treeNow(dir);

    if (target) out.push({ repo, dir, base, target });
  }

  return out;
}

const lost = (title: string, why: string): PanelDoc => ({ title, files: [], failed: [why] });

/** The files of the turn that began at `at`. */
export function loadTurn(ws: string, at: number): PanelDoc {
  const title = `turn ${clock(at)}`;
  const turn = turnAt(readTurnRing(metaDir(), ws), at);

  if (!turn) return lost(title, "that turn is no longer recorded (the last 20 are kept)");

  return { title, ...loadTargets(turnTargets(ws, turn), true, ws) };
}

/** The recorded patch of one edit as a viewer file. */
export function editFile(path: string, patch: string): LoadedFile | undefined {
  const parsed = analyze(parseDiff(patch), { generated: [] })[0];

  if (!parsed) return undefined;

  const { added, removed } = countChangedLines(changes(parsed));
  const dir = dirname(path);

  return {
    file: parsed,
    target: { repo: "", dir, base: "HEAD" },
    settings: { generated: [], context: EDIT_CONTEXT, relaxedContext: EDIT_CONTEXT },
    findings: [],
    ignoreComments: false,
    entry: { label: sgrOnly(parsed.path), status: parsed.status, added, removed, noise: parsed.noise ?? (showsFile(parsed) ? undefined : "noise") },
  };
}

/** One edit's hunk; when the hook never recorded it (a shell command wrote the file) that file's change in the turn the click came from. */
export function loadEdit(ws: string, target: Extract<PanelTarget, { kind: "edit" }>): PanelDoc {
  const rel = relative(wsDir(ws), target.path);
  const title = `edit · ${rel.startsWith("..") ? target.path : rel}`;
  const record = readEdit(metaDir(), ws, target.id);
  const file = record ? editFile(record.path, record.patch) : undefined;

  if (file) return { title, path: target.path, files: [file], failed: [] };

  if (target.turnAt === undefined) return lost(title, "no record of that edit");

  const turn = loadTurn(ws, target.turnAt);

  return { ...turn, title, path: target.path, files: turn.files.filter((f) => join(f.target.dir, f.file.path) === target.path) };
}

export const loadPanel = (ws: string, target: PanelTarget): PanelDoc => (target.kind === "turn" ? loadTurn(ws, target.at) : loadEdit(ws, target));
