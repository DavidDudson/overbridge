import { readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { historyStore, type HistoryStore, type StageRecord } from "./history";
import { isJsonObject, numberField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";
import { type Cell, type Progress, Stage, STAGES } from "./progress";
import { withLock, writeJsonAtomic } from "./progress-facts";

/**
 * Records each move of a workspace's progress bar to another stage as a `stage` history record. Every sidebar sees the
 * same move, so `<meta>/progress/<ws>.stage.json` holds the stage last recorded and only the first sidebar to see a
 * change, under its lock, appends the record.
 */

export const stageFile = (ws: string, meta = metaDir()) => join(meta, "progress", `${ws}.stage.json`);

/** What `stageFile` holds: the stage last recorded and when. */
export interface StageMark {
  stage: Stage;
  at: number;
}

/** The stage a bar counts as: mergeable once every cell up to it is done, else its current stage. */
export const trackedStage = (p: Pick<Progress, "current" | "mergeable">): Stage => (p.mergeable ? Stage.Mergeable : p.current);

function readRecorded(file: string): Stage | undefined {
  try {
    const raw = parseJson(readFileSync(file, "utf8"));
    const stage = isJsonObject(raw) ? stringField(raw, "stage") : undefined;

    return STAGES.find((s) => s === stage);
  } catch {
    return undefined;
  }
}

export function recordedStage(ws: string, sinceMs: number, meta = metaDir()): Stage | undefined {
  try {
    const raw = parseJson(readFileSync(stageFile(ws, meta), "utf8"));

    const mark = isJsonObject(raw) ? raw : {};
    const atMs = numberField(mark, "at");

    if (atMs === undefined || atMs < sinceMs) {
      return undefined;
    }

    return STAGES.find((s) => s === stringField(mark, "stage"));
  } catch {
    return undefined;
  }
}

export interface StageTracker {
  /** Record `p`'s stage for `ws` when it differs from the last one recorded. Never throws. */
  note: (ws: string, p: Pick<Progress, "current" | "mergeable"> & { cells: Readonly<Partial<Record<Stage, Cell>>> }, now?: number) => void;
}

/** The mark file's change time, or undefined when it is missing. */
function markTime(file: string): number | undefined {
  try {
    return statSync(file).mtimeMs;
  } catch {
    return undefined;
  }
}

/**
 * A tracker that remembers what it last saw per workspace and when the mark file last changed, so an unchanged bar
 * costs one stat. Another sidebar recording a move changes the file, and then this one checks again.
 */
export function createStageTracker(store: () => HistoryStore = historyStore, meta: () => string = metaDir): StageTracker {
  const seen = new Map<string, { stage: Stage; markAt: number | undefined }>();

  return {
    note(ws, p, now = Date.now()) {
      const stage = trackedStage(p);
      const last = seen.get(ws);

      if (last?.stage === stage && last.markAt === markTime(stageFile(ws, meta()))) {
        return;
      }

      try {
        const file = stageFile(ws, meta());

        const ran = withLock(`${file}.lock`, () => {
          const from = readRecorded(file);

          if (from !== stage) {
            const record: StageRecord = { kind: "stage", at: now, stage };
            const cell = p.cells[stage];

            if (cell !== undefined) {
              record.cell = cell;
            }

            if (from !== undefined) {
              record.from = from;
            }

            store().append(ws, record);
            writeJsonAtomic<StageMark>(file, { stage, at: now });
          }
          // the sidebar's render waits on this, so a held lock is tried again on the next poll
        }, 0);

        if (ran) {
          seen.set(ws, { stage, markAt: markTime(file) });
        }
      } catch {
        // tracking is best effort: the next poll tries again
      }
    },
  };
}
