/**
 * What the diff viewer shows, read from git: each claimed repo's changed files (as the focused analysis sees them) and the
 * side-by-side text for them. Impure and so kept apart from `diff-viewer.ts`; the layout of rows is there.
 */
import { difftFacts } from "./difft-facts";
import type { DiffView } from "./diff-view";
import { analyze, changes, count, type AnalyzedFile, parseDiff, renderStats, showsFile, sideRows, statsOf } from "./focused-diff";
import { contextLines, diffSettings, diffTargets, pickDiffTool, renderRepo, type DiffTarget } from "./panes";
import type { DiffConfig } from "./project-config";
import { pairRows, type ViewerFile } from "./diff-viewer";
import { spawnCwd } from "./util";

export interface LoadedFile {
  file: AnalyzedFile;
  target: DiffTarget;
  settings: DiffConfig;
  entry: ViewerFile;
}

/** Every changed file of every claimed repo for `view`'s scope; the files git could not diff are left out. */
export function loadFiles(ws: string, view: DiffView): LoadedFile[] {
  const targets = diffTargets(ws, view);
  const out: LoadedFile[] = [];

  for (const target of targets) {
    const settings = diffSettings(target.dir);

    const raw = Bun.spawnSync({
      cmd: ["git", "-C", target.dir, "-c", "core.quotepath=off", "diff", "--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", "--submodule=short", "--ignore-submodules=none", "-M", `-U${Math.max(3, settings.relaxedContext)}`, target.base, ...(target.target ? [target.target] : []), "--"],
      cwd: spawnCwd(),
      stdout: "pipe",
      stderr: "pipe",
    });

    if (raw.exitCode !== 0) continue;

    const files = analyze(parseDiff(raw.stdout.toString()), { facts: difftFacts(target.dir, target.base, undefined, undefined, target.target), generated: settings.generated });

    for (const file of files) {
      const { added, removed } = count(changes(file));
      const label = targets.length > 1 ? `${target.repo}/${file.path}` : file.path;
      const hidden = file.noise ?? (showsFile(file) ? undefined : "noise");

      out.push({ file, target, settings, entry: { label, status: file.status, added, removed, noise: hidden } });
    }
  }

  return out;
}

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
 * The whole diff as lines `width` columns wide. Focused: the mini diff's rows, side by side, `diff.context` lines (or the
 * relaxed count) around each change. Full: difftastic's side-by-side for each file (delta or git when it is missing).
 */
export function buildDoc(files: readonly LoadedFile[], view: DiffView, width: number): Doc {
  const lines: string[] = [];
  const starts: number[] = [];
  const tool = pickDiffTool({ difft: !!Bun.which("difft"), delta: !!Bun.which("delta") });

  for (const { file, target, settings, entry } of files) {
    starts.push(lines.length);
    lines.push(`${BOLD}── ${entry.label}${RESET}${DIM} (${file.status}) +${entry.added} −${entry.removed}${RESET}`);

    if (view.mode === "focused") {
      lines.push(...pairRows(sideRows(file, undefined, contextLines(settings, view.relaxed)), width));
    } else {
      const text = renderRepo(target.dir, target.base, width, tool, true, target.target, [...new Set([file.oldPath, file.path])]);
      const body = text.replace(/\n+$/, "").split("\n");

      lines.push(...(text.trim() ? body : [`${DIM}(no content change)${RESET}`]));
    }

    lines.push("");
  }

  return { lines, starts };
}
