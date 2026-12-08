import { appendFileSync, mkdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, parseJson, stringField } from "./json";
import { metaDir } from "./paths";
import type { WebhookHint } from "./webhook";

/** Hints from the webhook receiver for the next @prs refresh: `<meta>/watch-hints.jsonl`, appended by the server and taken whole by the refresh. */
export const hintsPath = () => join(metaDir(), "watch-hints.jsonl");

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

/** Take every young hint. The file is renamed first, so one appended meanwhile lands in a fresh file and none is lost or read twice. */
export function takeHints(now: number): WebhookHint[] {
  const taken = `${hintsPath()}.${process.pid}.taken`;

  try {
    renameSync(hintsPath(), taken);
  } catch {
    return [];
  }

  try {
    return readFileSync(taken, "utf8").split("\n").flatMap((line) => {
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
  } finally {
    rmSync(taken, { force: true });
  }
}
