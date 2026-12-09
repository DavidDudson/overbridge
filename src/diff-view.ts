/**
 * What the diff pane shows, and how it is kept between renders. Two switches: the scope (`branch`: everything since the
 * default branch; `turn`: only what the last agent turn changed) and the mode (`focused`: noise collapsed, the default;
 * `full`: the whole diff through difftastic or delta). The viewer's own keys (and
 * `overbridge diff --toggle`) flip them, and the turns panel pins a turn with `at`; each writes `<meta>/diff-view/<ws>.json`; the diff pane and an overlay open on that view.
 */
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, parseJson, stringField } from "./json";

export type DiffScope = "branch" | "turn";

export type DiffMode = "focused" | "full";

export interface DiffView {
  scope: DiffScope;
  mode: DiffMode;
  /** Focused mode keeps `diff.relaxed-context` lines around a change instead of `diff.context`. */
  relaxed: boolean;
  /** The turn scope shows the turn that began at this time (a ring turn's `at`); unset follows the newest turn. */
  at?: number;
}

export const DEFAULT_VIEW: DiffView = { scope: "branch", mode: "focused", relaxed: false };

export const diffViewPath = (meta: string, ws: string) => join(meta, "diff-view", `${ws}.json`);

/** The view a file holds; any field it does not hold validly keeps its default. */
export function parseView(text: string): DiffView {
  try {
    const raw = parseJson(text);

    if (!isJsonObject(raw)) return { ...DEFAULT_VIEW };

    const at = numberField(raw, "at");
    const view: DiffView = { scope: stringField(raw, "scope") === "turn" ? "turn" : "branch", mode: stringField(raw, "mode") === "full" ? "full" : "focused", relaxed: raw.relaxed === true };

    return at === undefined ? view : { ...view, at };
  } catch {
    return { ...DEFAULT_VIEW };
  }
}

export function readDiffView(meta: string, ws: string): DiffView | undefined {
  try {
    return parseView(readFileSync(diffViewPath(meta, ws), "utf8"));
  } catch {
    return undefined;
  }
}

export function writeDiffView(meta: string, ws: string, view: DiffView) {
  const file = diffViewPath(meta, ws);
  const tmp = `${file}.${process.pid}.tmp`;

  mkdirSync(join(meta, "diff-view"), { recursive: true });

  try {
    writeFileSync(tmp, JSON.stringify(view));
    renameSync(tmp, file);
  } catch (e) {
    rmSync(tmp, { force: true });
    throw e;
  }
}

export type ViewSwitch = "scope" | "mode" | "context";

export const isViewSwitch = (s: string): s is ViewSwitch => s === "scope" || s === "mode" || s === "context";

/** The view after flipping one switch. */
export function toggled(view: DiffView, what: ViewSwitch): DiffView {
  if (what === "scope") return { ...view, scope: view.scope === "turn" ? "branch" : "turn" };

  if (what === "mode") return { ...view, mode: view.mode === "focused" ? "full" : "focused" };

  return { ...view, relaxed: !view.relaxed };
}

const GREEN = "\x1b[32m";
const RED = "\x1b[31m";
const BOLD = "\x1b[1m";
const DIM = "\x1b[2m";
const RESET = "\x1b[0m";

export interface Numstat {
  files: number;
  added: number;
  deleted: number;
}

/** Totals from `git diff --numstat`: one row per file, `-` counts (binary files) adding nothing. */
export function parseNumstat(text: string): Numstat {
  const total: Numstat = { files: 0, added: 0, deleted: 0 };

  for (const line of text.split("\n")) {
    const m = /^(\d+|-)\t(\d+|-)\t/.exec(line);

    if (!m) continue;

    total.files++;
    total.added += m[1] === "-" ? 0 : Number(m[1]);
    total.deleted += m[2] === "-" ? 0 : Number(m[2]);
  }

  return total;
}

export const addNumstat = (a: Numstat, b: Numstat): Numstat => ({ files: a.files + b.files, added: a.added + b.added, deleted: a.deleted + b.deleted });

/** `3 files +68 −14`, additions green and deletions red. */
export const statsText = (n: Numstat) => `${n.files} file${n.files === 1 ? "" : "s"} ${GREEN}+${n.added}${RESET} ${RED}−${n.deleted}${RESET}`;

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });

/** Whether two views show the same thing. */
export const sameView = (a: DiffView, b: DiffView) => a.scope === b.scope && a.mode === b.mode && a.relaxed === b.relaxed && (a.scope === "branch" || a.at === b.at);

/** The header line every diff starts with: what is shown, how many files changed, and the lines added and deleted. */
export function headerLine(view: DiffView, n: Numstat, repo?: string): string {
  const what = `${view.scope === "turn" ? (view.at === undefined ? "last turn" : `turn ${clock(view.at)}`) : "branch"} · ${view.mode}${view.mode === "focused" && view.relaxed ? " · relaxed" : ""}`;

  return `${BOLD}${repo ? `${repo} · ` : ""}${what}${RESET} · ${statsText(n)}${DIM}  (t: turn/branch, m: focused/full, c: relaxed)${RESET}`;
}
