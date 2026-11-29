import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { estimateKey } from "./check-estimate";
import { isRecord, isString } from "./util";

/**
 * Which worktree tree each `overbridge check` command last passed on, in `<meta>/check-passes.json`. A check that already
 * passed on exactly this content (`worktreeTree`: HEAD plus every change, untracked files included) has nothing new to
 * say, so `overbridge check` answers it from here instead of queueing the run again. `--force` runs it anyway.
 */

export interface Pass {
  tree: string;
  atMs: number;
}

export type PassStore = Readonly<Record<string, Pass>>;

/** Commands remembered: enough for every repo's usual set, few enough to stay one small file. */
export const KEPT_PASSES = 500;

export const passesFile = (meta: string) => join(meta, "check-passes.json");

const isPass = (v: unknown): v is Pass => isRecord(v) && isString(v.tree) && Number.isFinite(v.atMs);

/** The store in `meta`; empty when missing or unreadable, since a lost pass only costs a rerun. */
export function readPasses(meta: string): PassStore {
  try {
    const parsed: unknown = JSON.parse(readFileSync(passesFile(meta), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, Pass][] => (isPass(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** Whether exactly `command` in `repo` last passed on `tree`. */
export const passedOn = (store: PassStore, repo: string, command: string, tree: string): boolean => store[estimateKey(repo, command)]?.tree === tree;

/** `store` with `command`'s pass on `tree` recorded, the oldest dropped past `KEPT_PASSES`. */
export function withPass(store: PassStore, repo: string, command: string, tree: string, atMs: number): PassStore {
  const key = estimateKey(repo, command);

  return Object.fromEntries([...Object.entries(store).filter(([k]) => k !== key), [key, { tree, atMs }] as const].slice(-KEPT_PASSES));
}

/** Record a pass. Two checks ending together can drop one entry, which only costs a rerun. Never throws. */
export function recordPass(meta: string, repo: string, command: string, tree: string, atMs = Date.now()) {
  try {
    const tmp = `${passesFile(meta)}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(withPass(readPasses(meta), repo, command, tree, atMs)) + "\n");
    renameSync(tmp, passesFile(meta));
  } catch {
    // best effort
  }
}
