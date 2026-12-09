/**
 * Opening a turn in the editor, pure: which folder (the repo the turn mostly touched, else the folder holding every repo), which
 * file to land on (one the turn edited), and the commands for each editor, ending in its diff view when it has one that takes two files.
 */
import { join } from "node:path";
import { dominantRepo, type TurnEntry } from "./turns";
import type { TurnFile } from "./turn-snapshot";

export type EditorKind = "vscode" | "zed" | "webstorm" | "other";

export interface Editor {
  kind: EditorKind;
  /** The command and its own leading arguments. */
  cmd: string[];
}

/** One process to start; the next waits for it to exit, so the folder is open before its diff is asked for. */
export interface Launch {
  cmd: string[];
}

/** The folder to open: the repo the turn mostly touched, else `wsDir`, which holds every repo. */
export const folderFor = (turn: TurnEntry, wsDir: string): { dir: string; repo?: string } => {
  const repo = dominantRepo(turn.files);

  return repo ? { dir: join(wsDir, repo), repo } : { dir: wsDir };
};

/**
 * The file to land on: the picked one, else the turn's biggest change in the folder's repo (any repo when the folder holds all of
 * them). `exists` filters out files the turn deleted.
 */
export function landingFor(turn: TurnEntry, repo: string | undefined, picked: TurnFile | undefined, exists: (f: TurnFile) => boolean): TurnFile | undefined {
  if (picked && exists(picked)) return picked;

  return turn.files.find((f) => (repo === undefined || f.repo === repo) && exists(f));
}

/** The commands to open `dir`, landing on `file` and, when `old` (the file as the turn found it) is given, showing the diff against it. */
export function launchesFor(editor: Editor, dir: string, file: string | undefined, old: string | undefined): Launch[] {
  const [head, ...lead] = editor.cmd;

  if (!head) return [];

  const base = (...rest: string[]): Launch => ({ cmd: [head, ...lead, ...rest] });

  switch (editor.kind) {
    case "vscode":
      return [base(dir, ...(file ? ["--goto", file] : [])), ...(file && old ? [base("--reuse-window", "--diff", old, file)] : [])];
    case "zed":
      return [base(dir, ...(file ? [file] : [])), ...(file && old ? [base("--diff", old, file)] : [])];
    case "webstorm":
      return [base(dir, ...(file ? [file] : [])), ...(file && old ? [base("diff", old, file)] : [])];
    default:
      return [base(dir, ...(file ? [file] : []))];
  }
}
