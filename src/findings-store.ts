import { appendFileSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { type FindingsRecord, resolve, type ResolvedStore } from "./findings";
import { isJsonObject, type JsonObject, type JsonValue, numberField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";

/**
 * The durable store of review findings: one JSON line per record in `<meta>/findings/<ws>.jsonl` (0600), next to `history` but apart from
 * it, because these lines keep a reviewer's full text and history never keeps any. Append-only; `resolve` in `findings.ts` folds it.
 */

const findingsDir = () => join(metaDir(), "findings");

const safe = (ws: string) => ws.replace(/[^\w@.-]/g, "_");

const KINDS = new Set(["finding", "disposition", "finding-link"]);

const isStored = (v: JsonValue): v is JsonObject & FindingsRecord => isJsonObject(v) && numberField(v, "at") !== undefined && KINDS.has(stringField(v, "kind") ?? "");

export interface FindingsStore {
  append(ws: string, records: readonly FindingsRecord[]): void;
  read(ws: string): FindingsRecord[];
  all(): FindingsRecord[];
}

/** The store under `dir` (the meta folder's own by default). */
export function fileFindingsStore(dir = findingsDir()): FindingsStore {
  const file = (ws: string) => join(dir, `${safe(ws)}.jsonl`);

  const read = (ws: string): FindingsRecord[] => {
    try {
      return readFileSync(file(ws), "utf8")
        .split("\n")
        .flatMap((line) => {
          if (!line) return [];

          try {
            const v = parseJson(line);

            return isStored(v) ? [v] : [];
          } catch {
            return [];
          }
        });
    } catch {
      return [];
    }
  };

  return {
    append(ws, incoming) {
      let records = incoming;

      // a finding already stored is not stored again: re-ingesting a thread or re-aggregating a panel must not grow the file or move the finding past its disposition
      const have = new Set(read(ws).flatMap((r) => (r.kind === "finding" ? [r.id] : [])));
      const fresh = records.filter((r) => r.kind !== "finding" || !have.has(r.id));

      if (fresh.length === 0) return;
      records = fresh;
      mkdirSync(dir, { recursive: true, mode: 0o700 });
      appendFileSync(file(ws), records.map((r) => JSON.stringify(r) + "\n").join(""), { mode: 0o600 });
    },
    read,
    all() {
      try {
        return readdirSync(dir)
          .filter((f) => f.endsWith(".jsonl"))
          .flatMap((f) => read(f.slice(0, -".jsonl".length)));
      } catch {
        return [];
      }
    },
  };
}

export const findingsStore = (): FindingsStore => fileFindingsStore();

/** The resolved findings and links of the last `days` days, for the panes' stats. */
export function readFindings(days: number, now = Date.now()): ResolvedStore {
  return resolve(findingsStore().all(), now - days * 24 * 60 * 60 * 1000);
}
