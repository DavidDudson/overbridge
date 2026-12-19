import { join } from "node:path";
import { repoOf, root } from "./paths";
import type { ProjectConfig, RootLayers } from "./project-config";

const CONFIG_FILE = "overbridge.yml";
const ROOT_CONFIG_FILE = "config.yml";

/** How long `cachedRootLayers` keeps one read of the root config. */
const ROOT_CACHE_MS = 30_000;

/** The `ob` binary the config is read through: `OVERBRIDGE_OB`, else the e2e binary a test names, else `ob` on PATH. */
function obProgram(): string {
  const found = process.env.OVERBRIDGE_OB || process.env.OVERBRIDGE_E2E_BIN || Bun.which("ob");

  if (!found) throw new Error("reading the config needs the ob binary: put ob on PATH or set OVERBRIDGE_OB");

  return found;
}

/** A regular expression the Rust side hands over as `{ regex, flags }`. */
const isRegexValue = (value: object): value is { regex: string; flags: string } => {
  const keys = Object.keys(value);

  return keys.length === 2 && "regex" in value && "flags" in value && typeof value.regex === "string" && typeof value.flags === "string";
};

/** `value` with every `{ regex, flags }` turned into a `RegExp`. */
function revive(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(revive);

  if (typeof value !== "object" || value === null) return value;

  if (isRegexValue(value)) return new RegExp(value.regex, value.flags);

  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, revive(item)]));
}

/** Run `ob config <args>` and parse its one JSON line. A refusal throws with the message `ob` printed, without its `overbridge: ` prefix. */
function configJson<T>(args: readonly string[], input?: string): T {
  const run = Bun.spawnSync({ cmd: [obProgram(), "config", ...args], env: process.env, stdin: input === undefined ? "ignore" : Buffer.from(input), stdout: "pipe", stderr: "pipe" });

  if (run.exitCode !== 0) {
    const message = run.stderr.toString().trim().replace(/^overbridge: /, "") || `ob config ${args[0]} exited ${run.exitCode}`;

    throw new Error(message);
  }

  // SAFETY: `ob config root|resolve` prints the JSON the TypeScript parser used to build, regexes aside, and `revive` restores those.
  return revive(JSON.parse(run.stdout.toString())) as T;
}

export const rootConfigPath = () => join(root(), ROOT_CONFIG_FILE);

/** The root config's layers, read through `ob config root`. A missing file has defaults. */
export function loadRootLayers(): RootLayers {
  return configJson<RootLayers>(["root"]);
}

let cache: { at: number; layers: RootLayers | undefined } | undefined;

/** `loadRootLayers` kept for 30 s; undefined when the config is broken, so a periodic reader falls back to its defaults. */
export function cachedRootLayers(now: number = Date.now()): RootLayers | undefined {
  if (cache && now - cache.at < ROOT_CACHE_MS) return cache.layers;
  let layers: RootLayers | undefined;

  try {
    layers = loadRootLayers();
  } catch {
    layers = undefined;
  }

  cache = { at: now, layers };

  return layers;
}

export function resetRootLayersCache(): void {
  cache = undefined;
}

/** `<repoDir>/overbridge.yml` with the root layers applied; `repo` defaults to the repo of the worktree `repoDir` is in. */
export function loadRepoConfig(repoDir: string, repo = repoOf(repoDir)): ProjectConfig {
  return configJson<ProjectConfig>(["resolve", ...(repo === undefined ? [] : ["--repo", repo]), "--file", join(repoDir, CONFIG_FILE)]);
}

/** A repo file's text (`undefined`: none) with the root layers applied, as the committed copy of a repo's config. */
export function resolveCommitted(text: string | undefined, repo: string | undefined, file: string): ProjectConfig {
  const args = ["resolve", ...(repo === undefined ? [] : ["--repo", repo]), ...(text === undefined ? [] : ["--stdin", "--label", file])];

  return configJson<ProjectConfig>(args, text);
}

/** The config the root layers alone give `repo` under `owner`: what a branch's own file can never change. */
export function resolveRootOnly(repo: string | undefined, owner?: string): ProjectConfig {
  return configJson<ProjectConfig>(["resolve", ...(repo === undefined ? [] : ["--repo", repo]), ...(owner === undefined ? [] : ["--owner", owner])]);
}

/** `repo`'s `mcp-servers` from the root layers alone. */
export const rootMcpServers = (repo: string, owner?: string): string[] => resolveRootOnly(repo, owner).mcpServers;

/** `repo`'s `ci.gates` from the root layers alone. */
export const rootCiGates = (repo: string | undefined, owner?: string): string[] => resolveRootOnly(repo, owner).ci.gates;

/** Whether any root layer sets `ci.gates`. */
export function hasRootCiGates(layers: RootLayers): boolean {
  const all = [layers.defaults, ...Object.values(layers.owners), ...Object.values(layers.repos)];

  return all.some((layer) => {
    const ci = layer?.ci;

    return typeof ci === "object" && ci !== null && !Array.isArray(ci) && Array.isArray(ci.gates) && ci.gates.length > 0;
  });
}

