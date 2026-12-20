import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { dropHints, HINT_MAX_AGE_MS, takeHints, type WebhookHint } from "../src/watch-hints";

describe("hint file", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-hints-"));
    process.env.OVERBRIDGE_ROOT = tmp;
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
  });

  afterEach(() => {
    if (saved === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = saved;
    rmSync(tmp, { recursive: true, force: true });
  });

  const hintsFile = () => join(tmp, ".overbridge", "watch-hints.jsonl");
  const appendHint = (h: WebhookHint) => appendFileSync(hintsFile(), JSON.stringify(h) + "\n");
  const hintsPending = () => existsSync(hintsFile());

  const hint = (at: number, n = 1): WebhookHint => ({ repo: "o/r", numbers: [n], event: "push", delivery: "d", at });

  test("hints are taken once, whole, and young ones only", () => {
    expect(hintsPending()).toBe(false);
    expect(takeHints(1_000)).toEqual([]);
    appendHint(hint(1_000, 1));
    appendHint(hint(1_000 + HINT_MAX_AGE_MS + 5, 2));
    expect(hintsPending()).toBe(true);
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2]]);
    expect(hintsPending()).toBe(false);

    // taken hints stay until dropped, so a refresh that dies after taking them does not lose them
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2]]);
    appendHint(hint(1_000 + HINT_MAX_AGE_MS + 6, 3));
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2], [3]]);
    dropHints();
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10)).toEqual([]);
  });

  test("a corrupt line is skipped", () => {
    appendHint(hint(10));
    appendFileSync(hintsFile(), "garbage\n{\"repo\":1}\n");
    expect(takeHints(20)).toHaveLength(1);
  });
});
