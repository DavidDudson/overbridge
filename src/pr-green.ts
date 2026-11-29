import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isJsonObject, parseJson, stringField } from "./json";
import { metaDir } from "./paths";
import { bucketOf, CheckBucket, newestPerName } from "./pr-checks";
import type { PrView } from "./top";

/**
 * When each PR's CI first went green. The server's PR batch already reads every claimed PR's checks, so it notes the
 * moment here, with no new `gh` call: the time is the newest check's `completedAt` once every check on the head commit
 * has passed (the observation time when GitHub gave none). Only the first green is kept. `<meta>/pr-green.json` maps
 * `owner/name#number` to an ISO time; the stats export reads it.
 */

export const greenFile = () => join(metaDir(), "pr-green.json");

const keyOf = (repo: string, number: number) => `${repo}#${number}`;

/** The ISO time `view`'s checks all went green, or undefined while any is pending, failed or there are none. `observed` stands in for a missing completion time. */
export function greenAt(view: PrView | null | undefined, observed: number): string | undefined {
  const contexts = newestPerName(view?.statusCheckRollup ?? []);

  if (!contexts.length) return undefined;
  const buckets = contexts.map((c) => bucketOf(c.status === undefined ? (c.state ?? "PENDING") : c.status === "COMPLETED" ? (c.conclusion ?? "COMPLETED") : c.status));

  if (!buckets.every((b) => b === CheckBucket.Pass || b === CheckBucket.Skipping) || !buckets.includes(CheckBucket.Pass)) return undefined;
  const times = contexts.flatMap((c) => (c.completedAt ? [Date.parse(c.completedAt)] : [])).filter((t) => !Number.isNaN(t));

  return new Date(times.length ? Math.max(...times) : observed).toISOString();
}

/** The recorded first-green times by `owner/name#number`. */
export function readGreens(file = greenFile()): Record<string, string> {
  try {
    const raw = parseJson(readFileSync(file, "utf8"));

    return isJsonObject(raw) ? Object.fromEntries(Object.keys(raw).flatMap((k) => (stringField(raw, k) ? [[k, stringField(raw, k)!]] : []))) : {};
  } catch {
    return {};
  }
}

/** The first-green time of a PR, if one was recorded. */
export const greenOf = (greens: Record<string, string>, repo: string, number: number): string | undefined => greens[keyOf(repo, number)];

/**
 * Note the PRs in `prs` (one repo's batch reply) that are green and have no first-green time yet. Writes only when
 * something is new. Best effort: a failure never reaches the batch.
 */
export function recordGreens(repo: string, prs: Record<number, PrView | null | undefined>, now = Date.now(), file = greenFile()): number {
  try {
    const known = readGreens(file);
    let added = 0;

    for (const [n, view] of Object.entries(prs)) {
      const key = keyOf(repo, Number(n));
      const at = known[key] === undefined ? greenAt(view, now) : undefined;

      if (at === undefined) continue;
      known[key] = at;
      added++;
    }

    if (added === 0) return 0;
    mkdirSync(dirname(file), { recursive: true, mode: 0o700 });
    const tmp = `${file}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(known), { mode: 0o600 });
    renameSync(tmp, file);

    return added;
  } catch {
    return 0;
  }
}
