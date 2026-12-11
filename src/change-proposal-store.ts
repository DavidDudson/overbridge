/**
 * The proposal batch of one workspace, `<meta>/propose/<ws>.json`. The agent (add, update) and the review pane (decisions) both write
 * it, so every change is a read-modify-write under an mkdir lock, written by atomic rename.
 */
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Batch, type ChangeProposal, emptyBatch, isOpen, Status } from "./change-proposal";
import { Kind } from "./change-proposal-classify";
import { withLock } from "./diff-focus";
import { isJsonBoolean, isJsonObject, type JsonValue, numberField, parseJson, stringField } from "./json";

export const batchPath = (meta: string, ws: string): string => join(meta, "propose", `${ws}.json`);

const kindOf = (s: string | undefined): Kind | undefined => Object.values(Kind).find((k) => k === s);

const statusOf = (s: string | undefined): Status | undefined => Object.values(Status).find((k) => k === s);

/** One stored proposal, or undefined when a field is missing or of the wrong kind. */
function proposalOf(v: JsonValue): ChangeProposal | undefined {
  if (!isJsonObject(v)) return undefined;

  const id = numberField(v, "id");
  const dir = stringField(v, "dir");
  const file = stringField(v, "file");
  const kind = kindOf(stringField(v, "kind"));
  const why = stringField(v, "why");
  const diff = stringField(v, "diff");
  const status = statusOf(stringField(v, "status"));
  const rev = numberField(v, "rev");

  if (id === undefined || dir === undefined || file === undefined || kind === undefined || why === undefined || diff === undefined || status === undefined || rev === undefined) return undefined;

  const p: ChangeProposal = { id, dir, file, kind, why, diff, applied: v.applied === true, status, rev };
  const note = stringField(v, "note");
  const error = stringField(v, "error");

  if (note !== undefined) p.note = note;

  if (error !== undefined) p.error = error;

  if (isJsonBoolean(v.reported)) p.reported = v.reported;

  return p;
}

/** The batch in `text`; an empty one when it is not a batch. */
export function parseBatch(text: string): Batch {
  const raw = parseJson(text);

  if (!isJsonObject(raw) || raw.v !== 1 || !Array.isArray(raw.proposals)) return emptyBatch();

  const batch: Batch = { v: 1, nextId: numberField(raw, "nextId") ?? 1, proposals: raw.proposals.flatMap((p) => proposalOf(p) ?? []) };
  const waiter = numberField(raw, "waiter");
  const ui = numberField(raw, "ui");

  if (waiter !== undefined) batch.waiter = waiter;

  if (ui !== undefined) batch.ui = ui;

  return batch;
}

export function readBatch(meta: string, ws: string): Batch {
  try {
    return parseBatch(readFileSync(batchPath(meta, ws), "utf8"));
  } catch {
    return emptyBatch();
  }
}

/** Applies `f` to the stored batch and writes what it returns; hands back that batch. A throw writes nothing. */
export function updateBatch(meta: string, ws: string, f: (b: Batch) => Batch): Batch {
  const file = batchPath(meta, ws);

  mkdirSync(join(meta, "propose"), { recursive: true, mode: 0o700 });

  return withLock(
    `${file}.lock`,
    () => {
      const next = f(readBatch(meta, ws));
      const tmp = `${file}.${process.pid}.tmp`;

      try {
        writeFileSync(tmp, JSON.stringify(next), { mode: 0o600 });
        renameSync(tmp, file);
      } catch (e) {
        rmSync(tmp, { force: true });
        throw e;
      }

      return next;
    },
    "propose",
  );
}

export const openProposals = (meta: string, ws: string): number => readBatch(meta, ws).proposals.filter(isOpen).length;

export const pendingProposals = (meta: string, ws: string): number => readBatch(meta, ws).proposals.filter((p) => p.status === Status.Pending).length;

export const clearBatch = (meta: string, ws: string): void => rmSync(batchPath(meta, ws), { force: true });
