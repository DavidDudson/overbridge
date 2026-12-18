import { appendFileSync, mkdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";

/** A webhook delivery that moved PRs: obd's receiver writes it, the next @prs refresh reads it. */
export interface WebhookHint {
  repo: string;
  numbers: number[];
  event: string;
  delivery: string;
  at: number;
}

/** Hints from the webhook receiver for the next @prs refresh: `<meta>/watch-hints.jsonl`, appended by the server and taken whole by the refresh. */
const hintsPath = () => join(metaDir(), "watch-hints.jsonl");

/** A hint older than this is dropped: the reconcile poll has long since covered it. */
export const HINT_MAX_AGE_MS = 15 * 60_000;

export function appendHint(hint: WebhookHint): void {
  mkdirSync(metaDir(), { recursive: true });
  appendFileSync(hintsPath(), JSON.stringify(hint) + "\n", { mode: 0o600 });
}

/** Whether any hint waits, without taking it. */
export function hintsPending(): boolean {
  try {
    return readFileSync(hintsPath(), "utf8").length > 0;
  } catch {
    return false;
  }
}

const takenPath = () => `${hintsPath()}.taken`;

/** Delete the hints `takeHints` returned. Call it once the read they asked for is written; until then a crash leaves them for the next take. */
export function dropHints(): void {
  rmSync(takenPath(), { force: true });
}

/** Take every young hint, left over from an earlier take included. The live file is renamed first, so one appended meanwhile lands in a fresh file and none is lost or read twice; the taken file stays until `dropHints`. */
export function takeHints(now: number): WebhookHint[] {
  const fresh = `${hintsPath()}.${process.pid}.new`;

  try {
    renameSync(hintsPath(), fresh);
    appendFileSync(takenPath(), readFileSync(fresh, "utf8"), { mode: 0o600 });
  } catch {
    // no new hints, or the file was already taken
  }

  rmSync(fresh, { force: true });

  try {
    return readFileSync(takenPath(), "utf8").split("\n").flatMap((line) => {
      try {
        const o = parseJson(line);
        const repo = isJsonObject(o) ? stringField(o, "repo") : undefined;
        const at = isJsonObject(o) ? numberField(o, "at") : undefined;

        if (!isJsonObject(o) || !repo || at === undefined || now - at > HINT_MAX_AGE_MS) return [];

        return [{ repo, at, numbers: Array.isArray(o.numbers) ? o.numbers.filter((n): n is number => Number.isInteger(n)) : [], event: stringField(o, "event") ?? "", delivery: stringField(o, "delivery") ?? "" }];
      } catch {
        return [];
      }
    });
  } catch {
    return [];
  }
}
