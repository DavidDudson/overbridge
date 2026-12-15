import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { metaDir } from "./paths";
import { type ShadowRecord } from "./shadow-stats";
import { isNumber, isRecord, isString } from "./util";

/** The folder `ob guard-shadow` writes its mismatches to. */
export const shadowDir = () => join(metaDir(), "guard-shadow");

/** One line as a record; undefined for a torn or foreign line. */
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

/** Every shadow record of every workspace. */
export function readShadowRecords(dir: string = shadowDir()): ShadowRecord[] {
  if (!existsSync(dir)) return [];

  return readdirSync(dir)
    .filter((name) => name.endsWith(".jsonl"))
    .flatMap((name) => {
      try {
        return readFileSync(join(dir, name), "utf8").split("\n").flatMap((line) => parseShadowLine(line) ?? []);
      } catch {
        return [];
      }
    });
}
