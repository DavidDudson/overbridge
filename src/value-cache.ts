import { isYoung } from "./stamp";
import { mkdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { homedir } from "node:os";
import { join } from "node:path";
import { metaDir } from "./paths";

/**
 * Slow-changing values (who `gh` is signed in as, a repo's merge settings) kept for a TTL in `<meta>/values.json`, so
 * every process (pane, hook child, server worker) reads one fetch instead of making its own. A file, not the server's
 * memory: the callers are synchronous and must work with the server down. Imports node builtins and `paths.ts` only.
 */

export const USER_TTL_MS = 60 * 60_000;
export const MERGE_SETTINGS_TTL_MS = 60 * 60_000;

/** Entries older than this are dropped on write. Long, so a repo's last-good merge settings still back a failed fetch. */
const KEEP_MS = 90 * 24 * 60 * 60_000;

type Entry = { value: string; at: number };

const file = () => join(metaDir(), "values.json");

function read(): Record<string, Entry> {
  try {
    return JSON.parse(readFileSync(file(), "utf8"));
  } catch {
    return {};
  }
}

/**
 * The value for `key`: the stored one while it is under `ttlMs` old, else `fetch()`'s result, stored. A failed fetch
 * (undefined) serves the last stored value of any age, so an outage never blanks it; with none, undefined. `staleOnError: false`
 * is for a caller that must not act on an old value.
 */
export function cachedValue(key: string, ttlMs: number, fetch: () => string | undefined, now = Date.now(), staleOnError = true): string | undefined {
  const entry = read()[key];

  if (entry && isYoung(entry.at, now, ttlMs)) return entry.value;
  const value = fetch();

  if (value === undefined) return staleOnError ? entry?.value : undefined;

  try {
    // entries long past any TTL (a signed-out account's `gh:user:<stamp>`) are dropped as the file is rewritten
    const kept = Object.fromEntries(Object.entries(read()).filter(([, e]) => now - e.at < KEEP_MS));
    const entries = { ...kept, [key]: { value, at: now } };
    mkdirSync(metaDir(), { recursive: true });
    // server workers share a pid, so the temp name needs more than that
    const tmp = `${file()}.${process.pid}.${randomUUID()}.tmp`;
    writeFileSync(tmp, JSON.stringify(entries, null, 2) + "\n");
    renameSync(tmp, file());
  } catch {
    // an unwritable cache only costs the next caller a fetch
  }

  return value;
}

/**
 * Changes when the signed-in `gh` account does: `gh auth switch` and `gh auth login` rewrite `hosts.yml`, and a token in
 * the environment names the account directly. Part of any key whose value belongs to the account.
 */
export function ghAccountStamp(): string {
  const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN;

  if (token) return `token-${Bun.hash(token).toString(36)}`;
  const dir = process.env.GH_CONFIG_DIR || join(process.env.XDG_CONFIG_HOME || join(homedir(), ".config"), "gh");

  try {
    return String(Math.trunc(statSync(join(dir, "hosts.yml")).mtimeMs));
  } catch {
    return "none";
  }
}

/** Who `gh` is signed in as, from the cache only (never asking `gh`): undefined until a read has filled it. For a pane that must not wait. */
export const knownGhLogin = (now = Date.now()): string | undefined => cachedValue(`gh:user:${ghAccountStamp()}`, USER_TTL_MS, () => undefined, now);

/** Who `gh` is signed in as: `read`'s answer, kept per signed-in account for `USER_TTL_MS`. */
export const cachedGhLogin = (read: () => string | undefined, now = Date.now()): string | undefined => cachedValue(`gh:user:${ghAccountStamp()}`, USER_TTL_MS, read, now);
