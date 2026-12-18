/**
 * What the diff viewer shows, read from git: each claimed repo's changed files (as the focused analysis sees them) and the
 * side-by-side text for them. Impure and so kept apart from `diff-viewer.ts`; the layout of rows is there.
 */
import { difftFacts } from "./difft-facts";
import { difftOptions, ignoreCommentsFor } from "./difft-options";
import type { DiffView } from "./diff-view";
import { analyze, changes, countChangedLines, type AnalyzedFile, parseDiff, renderStats, showsFile, sideRows, statsOf } from "./focused-diff";
import { contextLines, diffSettings, diffTargets, pickDiffTool, rawFocusedDiff, renderRepo, type DiffTarget } from "./panes";
import type { DiffConfig } from "./project-config";
import { inlineRows, pairRows, sgrOnly, ViewerLayout, type ViewerFile } from "./diff-viewer";
import { type HeldFinding, readHeld } from "./review-held";
import { findingRows, labelWithFindings } from "./review-marks";

export interface LoadedFile {
  file: AnalyzedFile;
  target: DiffTarget;
  settings: DiffConfig;
  entry: ViewerFile;
  /** The review feedback held for this workspace's PR, shown above each file it names. */
  findings: readonly HeldFinding[];
  /** The full mode leaves comment-only changes out (zero-comments mode, no comment up for review). */
  ignoreComments: boolean;
}

export interface Loaded {
  files: LoadedFile[];
  /** Repos whose diff git could not produce, each with its reason, so a failure never reads as no changes. */
  failed: string[];
}

/** Every changed file of every claimed repo for `view`'s scope. */
export const loadFiles = (ws: string, view: DiffView): Loaded => loadTargets(diffTargets(ws, view), view.scope === "turn", ws);

/** Loads of closed turns, kept: both sides are trees, so the result cannot change and moving back to a turn is free. */
const closedLoads = new Map<string, Loaded>();

const CLOSED_LOADS_MAX = 40;

/** Every changed file of `targets`; `turn` words a failed read as a turn start that may have been pruned. */
export function loadTargets(targets: readonly DiffTarget[], turn: boolean, ws?: string): Loaded {
  const closed = targets.length > 0 && targets.every((t) => t.target !== undefined);
  const findings = ws ? (readHeld(ws)?.findings ?? []) : [];
  const ignoreComments = ws ? ignoreCommentsFor(ws) : false;
  // the held review findings are folded into the load, so a changed review is a new key
  const key = closed ? JSON.stringify([turn, ws, targets.map((t) => [t.repo, t.base, t.target]), findings, ignoreComments]) : undefined;
  const hit = key ? closedLoads.get(key) : undefined;

  if (hit) return hit;

  const loaded = readTargets(targets, turn, findings, ignoreComments);

  // a failed read may be fixed by the next try, so only a clean load is kept
  if (key && !loaded.failed.length) {
    closedLoads.delete(key);
    closedLoads.set(key, loaded);

    if (closedLoads.size > CLOSED_LOADS_MAX) closedLoads.delete(closedLoads.keys().next().value!);
  }

  return loaded;
}

function readTargets(targets: readonly DiffTarget[], turn: boolean, findings: readonly HeldFinding[], ignoreComments: boolean): Loaded {
  const files: LoadedFile[] = [];
  const failed: string[] = [];

  for (const target of targets) {
    const settings = diffSettings(target.dir);
    const raw = rawFocusedDiff(target.dir, target.base, settings, target.target);

    if (raw.exitCode !== 0) {
      failed.push(`${target.repo}: git diff failed${turn ? " (the turn start may have been pruned)" : ""}: ${raw.stderr.toString().trim().split("\n")[0] ?? ""}`.trimEnd());

      continue;
    }

    for (const file of analyze(parseDiff(raw.stdout.toString()), { facts: difftFacts(target.dir, target.base, undefined, undefined, target.target), generated: settings.generated })) {
      const { added, removed } = countChangedLines(changes(file));
      const label = sgrOnly(labelWithFindings(targets.length > 1 ? `${target.repo}/${file.path}` : file.path, findings, file.path));
      const hidden = file.noise ?? (showsFile(file) ? undefined : "noise");

      files.push({ file, target, settings, findings, ignoreComments, entry: { label, status: file.status, added, removed, noise: hidden } });
    }
  }

  return { files, failed };
}

/** Focused mode drops files whose changes are all hidden: no name anywhere, only the hidden counts in `focusedSummary`. */
export const visibleFiles = (files: LoadedFile[], view: DiffView): LoadedFile[] => (view.mode === "focused" ? files.filter((f) => showsFile(f.file)) : files);

/** The focused counts for the summary view: files and lines before and after, and what hid the rest. */
export const focusedSummary = (files: readonly LoadedFile[]): string[] => (files.length ? renderStats(statsOf(files.map((f) => f.file))).split("\n") : []);

export interface Doc {
  lines: string[];
  /** First line of each file. */
  starts: number[];
}

const BOLD = "\x1b[1m";
const DIM = "\x1b[2m";
const RESET = "\x1b[0m";

/**
 * The whole diff as lines `width` columns wide. Focused: the mini diff's rows, `diff.context` lines (or the relaxed count)
 * around each change. Full: difftastic for each file (delta or git when it is missing). The split layout shows both side
 * by side, the inline one in a single column.
 */
export function buildDoc(files: readonly LoadedFile[], view: DiffView, width: number, layout: ViewerLayout = ViewerLayout.Split): Doc {
  const split = layout === ViewerLayout.Split;
  const lines: string[] = [];
  const starts: number[] = [];
  const tool = pickDiffTool({ difft: !!Bun.which("difft"), delta: !!Bun.which("delta") });

  for (const { file, target, settings, entry, findings, ignoreComments } of files) {
    starts.push(lines.length);
    lines.push(`${BOLD}── ${entry.label}${RESET}${DIM} (${file.status}) +${entry.added} −${entry.removed}${RESET}`);
    lines.push(...findingRows(findings, file.path, width));

    if (view.mode === "focused") {
      const rows = sideRows(file, undefined, contextLines(settings, view.relaxed));

      lines.push(...(split ? pairRows(rows, width) : inlineRows(rows, width)));
    } else {
      const text = renderRepo(target, { columns: width, tool, sideBySide: split, paths: [...new Set([file.oldPath, file.path])], options: difftOptions(settings, view.relaxed, ignoreComments) });
      const body = sgrOnly(text).replace(/\n+$/, "").split("\n");

      lines.push(...(text.trim() ? body : [`${DIM}(no content change)${RESET}`]));
    }

    lines.push("");
  }

  return { lines, starts };
}
