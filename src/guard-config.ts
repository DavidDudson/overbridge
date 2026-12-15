// The root config as the PreToolUse guard reads it. `project-config.ts` is 27 modules and about 15 ms of load on every
// tool call, so the few fields the guard uses are kept in a cache file keyed by config.yml's mtime and size and by the
// version, and `project-config` is imported only when the cache misses. Imports node builtins, `json.ts`, `paths.ts`,
// `version.ts`, `native-tools.ts` (the guard loads it anyway) and types, so the hook and guard may import it.
import { existsSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonBoolean, isJsonNumber, isJsonObject, isJsonString, type JsonValue } from "./json";
import { metaDir, root } from "./paths";
import { NATIVE_MODES } from "./native-tools";
import type { GuardConfig, NativeToolsConfig, RootLayers } from "./project-config";
import { overbridgeVersion } from "./version";

const RUST_HOOK_MODES = ["off", "shadow", "on"] as const;

/** What the guard reads of the root config. */
export interface GuardLayers {
  guard: GuardConfig;
  ghBulk: Pick<RootLayers["ghBulk"], "nudge" | "windowSeconds">;
  checkWake: Pick<RootLayers["checkWake"], "enabled">;
  nativeTools: NativeToolsConfig;
  watch: Pick<RootLayers["watch"], "localReview">;
  rust: Pick<RootLayers["rust"], "hook">;
}

/** The loader `guardReason` takes: it throws when config.yml is invalid, so the guard fails closed. */
export type LayersOf = () => GuardLayers;

/** Where the cache lives, in the meta folder. */
export const guardConfigCache = () => join(metaDir(), "guard-config.json");

/** The root config.yml; the same file as `rootConfigPath` in `project-config.ts` (tested). */
export const guardConfigFile = () => join(root(), "config.yml");

export const pickGuardLayers = (l: RootLayers): GuardLayers => ({ guard: l.guard, ghBulk: { nudge: l.ghBulk.nudge, windowSeconds: l.ghBulk.windowSeconds }, checkWake: { enabled: l.checkWake.enabled }, nativeTools: l.nativeTools, watch: { localReview: l.watch.localReview }, rust: { hook: l.rust.hook } });

const strings = (v: JsonValue | undefined): string[] | undefined => (Array.isArray(v) && v.every(isJsonString) ? v : undefined);

/** The cached layers read back field by field: anything that does not have the shape `pickGuardLayers` wrote is a miss. */
function decode(raw: JsonValue | undefined): GuardLayers | undefined {
  if (!isJsonObject(raw)) return undefined;

  const { guard, ghBulk, checkWake, nativeTools, watch, rust } = raw;

  if (!isJsonObject(guard) || !isJsonObject(ghBulk) || !isJsonObject(checkWake) || !isJsonObject(nativeTools) || !isJsonObject(watch) || !isJsonObject(rust)) return undefined;

  const readPaths = strings(guard.readPaths);
  const allow = strings(nativeTools.allow);
  const hook = RUST_HOOK_MODES.find((m) => m === rust.hook);
  const mode = NATIVE_MODES.find((m) => m === nativeTools.mode);
  const denyRaw = guard.deny;

  if (!readPaths || !allow || !mode || !hook || !Array.isArray(denyRaw)) return undefined;

  const deny: GuardConfig["deny"] = [];

  for (const d of denyRaw) {
    if (!isJsonObject(d) || !isJsonObject(d.pattern) || !isJsonString(d.pattern.regex) || !isJsonString(d.pattern.flags) || !isJsonString(d.reason)) return undefined;

    deny.push({ pattern: new RegExp(d.pattern.regex, d.pattern.flags), reason: d.reason });
  }

  const requireCheck = guard.requireCheck === undefined ? undefined : strings(guard.requireCheck);
  const requireCheckScripts = guard.requireCheckScripts === undefined ? undefined : strings(guard.requireCheckScripts);

  if ((guard.requireCheck !== undefined && !requireCheck) || (guard.requireCheckScripts !== undefined && !requireCheckScripts)) return undefined;

  if (!isJsonBoolean(ghBulk.nudge) || !isJsonNumber(ghBulk.windowSeconds) || !isJsonBoolean(checkWake.enabled) || !isJsonBoolean(watch.localReview)) return undefined;

  if (guard.readRootConfig !== undefined && !isJsonBoolean(guard.readRootConfig)) return undefined;

  return {
    guard: { readPaths, readRootConfig: guard.readRootConfig, deny, requireCheck, requireCheckScripts },
    ghBulk: { nudge: ghBulk.nudge, windowSeconds: ghBulk.windowSeconds },
    checkWake: { enabled: checkWake.enabled },
    nativeTools: { mode, allow },
    watch: { localReview: watch.localReview },
    rust: { hook },
  };
}

/** The key a cached copy must carry: the version and config.yml's mtime and size. Undefined when nothing may be cached: a dev checkout's code changes without a version. */
export function cacheKey(file: string, version = overbridgeVersion()): string | undefined {
  if (version === "dev" || process.env.OVERBRIDGE_NO_GUARD_CACHE) return undefined;

  if (!existsSync(file)) return `${version}|absent`;

  const s = statSync(file);

  // ctime cannot be set by `cp -p` or `touch -d`, so a same-size edit with a restored mtime still misses
  return `${version}|${s.mtimeMs}|${s.ctimeMs}|${s.size}`;
}

/** The cached layers for `key`, or undefined on a miss or a file that cannot be read. */
export function readCache(cache: string, key: string | undefined): GuardLayers | undefined {
  if (key === undefined) return undefined;

  try {
    const raw: JsonValue = JSON.parse(readFileSync(cache, "utf8"));

    return isJsonObject(raw) && raw.key === key ? decode(raw.layers) : undefined;
  } catch {
    return undefined;
  }
}

/** Best effort: a failed write only costs the next call a miss. Written beside the file and renamed, so a reader never sees half of it. */
export function writeCache(cache: string, key: string | undefined, layers: GuardLayers): void {
  if (key === undefined) return;

  try {
    const tmp = `${cache}.${process.pid}.tmp`;

    writeFileSync(tmp, JSON.stringify({ key, layers }, (_k: string, v: JsonValue | RegExp) => (v instanceof RegExp ? { regex: v.source, flags: v.flags } : v)), { mode: 0o600 });
    renameSync(tmp, cache);
  } catch {
    // the next call parses config.yml again
    rmSync(`${cache}.${process.pid}.tmp`, { force: true });
  }
}

/**
 * The guard's layers. A hit costs one stat and one small read; a miss loads `project-config` (the only import of it
 * on the guard's path), parses and validates config.yml as before, and keeps the result. An invalid config.yml
 * throws from the returned function, never from here, and is never cached.
 */
export async function guardLayersOf(file = guardConfigFile(), cache = guardConfigCache()): Promise<LayersOf> {
  const key = cacheKey(file);
  const hit = readCache(cache, key);

  if (hit) return () => hit;

  const { loadRootLayers } = await import("./project-config");

  return () => {
    const layers = pickGuardLayers(loadRootLayers(file));

    writeCache(cache, key, layers);

    return layers;
  };
}
