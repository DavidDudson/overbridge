import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { metaDir } from "./paths";
import { type ShadowRecord } from "./shadow-stats";
import { isNumber, isRecord, isString } from "./util";

/** The folder `ob guard-shadow` writes its mismatches and run logs to. */
export const shadowDir = () => join(metaDir(), "guard-shadow");

/** Everything the gate reads: the mismatch and error records, and the time of every compared call. */
export interface ShadowEvidence {
  records: ShadowRecord[];
  runs: number[];
}

/** One mismatch line as a record; undefined for a torn or foreign line. */
export function parseShadowLine(line: string): ShadowRecord | undefined {
  let value: unknown;

  try {
    value = JSON.parse(line);
  } catch {
    return undefined;
  }

  if (!isRecord(value) || !isNumber(value.at)) return undefined;

  const { at, kind, rule } = value;

  if (kind !== "verdict" && kind !== "reason" && kind !== "error") return undefined;

  const record: ShadowRecord = { at, kind };

  if (isString(rule)) record.rule = rule;

  return record;
}

/**
 * Every record and run time of every workspace. A file that cannot be read is evidence the gate cannot see, so it counts as a failed
 * run at `now` (rule `unreadable-file`) and the gate starts over: it never reads `ready` past a file it could not open.
 */
export function readShadowEvidence(dir: string = shadowDir(), now: number = Date.now()): ShadowEvidence {
  const evidence: ShadowEvidence = { records: [], runs: [] };

  if (!existsSync(dir)) return evidence;

  for (const name of readdirSync(dir).sort()) {
    const jsonl = name.endsWith(".jsonl");

    if (!jsonl && !name.endsWith(".runs")) continue;

    let lines: string[];

    try {
      lines = readFileSync(join(dir, name), "utf8").split("\n");
    } catch {
      evidence.records.push({ at: now, kind: "error", rule: "unreadable-file" });

      continue;
    }

    for (const line of lines) {
      if (jsonl) {
        const record = parseShadowLine(line);

        if (record) evidence.records.push(record);
      } else if (/^\d+$/.test(line)) {
        evidence.runs.push(Number(line));
      }
    }
  }

  return evidence;
}
