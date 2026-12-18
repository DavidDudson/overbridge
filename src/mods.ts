import { existsSync, lstatSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { isJsonObject, isJsonString } from "./json";
import { packageRoot, root } from "./paths";
import type { PluginSettings } from "./plugins";
import { listProcs } from "./proc";
import { ancestry } from "./agent-supervisor";
import { loadRootLayers } from "./project-config";
import { errorMessage, OverbridgeError } from "./util";

/** The marketplace overbridge writes into the mods folder; each mod is enabled as `<name>@${MODS_MARKETPLACE}`. */
const MODS_MARKETPLACE = "overbridge-mods";
const MANIFEST = join(".claude-plugin", "plugin.json");
const MARKETPLACE_FILE = join(".claude-plugin", "marketplace.json");

/** How a mod got into the mods folder. */
const ModSource = { Git: "git", Link: "link", Folder: "folder" } as const;

type ModSource = (typeof ModSource)[keyof typeof ModSource];

/** One subfolder of the mods folder. `plugin` is the name in its plugin.json, undefined when that is unreadable. */
export interface Mod {
  dir: string;
  folder: string;
  plugin?: string;
  version?: string;
  source: ModSource;
}

/**
 * Why a mods command that changes what loads may not run here, or undefined when it may. `ancestors` are the
 * executable names above this process: an agent can clear `CLAUDECODE` in its own command, but not the `claude`
 * process it runs under. A `!` command in Claude runs under it too, so the user runs these from a terminal.
 */
export function agentModsRefusal(env: Record<string, string | undefined>, ancestors: readonly string[]): string | undefined {
  return env.CLAUDECODE || ancestors.includes("claude")
    ? "mods change what every workspace Claude loads, so only the user may change them: ask them to run this in a terminal outside Claude"
    : undefined;
}

/** The executable names of this process's ancestors. */
export function ancestorNames(): string[] {
  const procs = new Map(listProcs().map((p) => [p.pid, p]));

  return ancestry(process.pid, (pid) => procs.get(pid)?.ppid).flatMap((pid) => procs.get(pid)?.comm ?? []);
}

/** The mods folder: the root config's `mods-dir` (absolute, `~/` or root-relative), else `mods` in Claude's config folder. */
export function modsDir(configured: string | undefined, home = homedir()): string {
  if (configured === undefined) {
    return join(process.env.CLAUDE_CONFIG_DIR || join(home, ".claude"), "mods");
  }

  if (configured === "~" || configured.startsWith("~/")) {
    return join(home, configured.slice(1));
  }

  return isAbsolute(configured) ? configured : resolve(root(), configured);
}

/** The mods folder the root config names. */
const configuredModsDir = () => modsDir(loadRootLayers().modsDir);

/** The fields of a mod's plugin.json that overbridge reads. */
interface Manifest {
  name?: string;
  version?: string;
}

function readManifest(dir: string): Manifest {
  try {
    const parsed: unknown = JSON.parse(readFileSync(join(dir, MANIFEST), "utf8"));

    if (!isJsonObject(parsed)) {
      return {};
    }

    return { name: isJsonString(parsed.name) ? parsed.name : undefined, version: isJsonString(parsed.version) ? parsed.version : undefined };
  } catch {
    return {};
  }
}

const isLink = (p: string) => {
  try {
    return lstatSync(p).isSymbolicLink();
  } catch {
    return false;
  }
};

/** Every mod in `dir`, by folder name. A missing folder holds none; dot folders (`.claude-plugin`) are not mods. */
export function listMods(dir: string): Mod[] {
  if (!existsSync(dir)) {
    return [];
  }

  return readdirSync(dir, { withFileTypes: true })
    .filter((e) => !e.name.startsWith(".") && (e.isDirectory() || e.isSymbolicLink()))
    .map((e) => e.name)
    .toSorted()
    .map((folder) => {
      const path = join(dir, folder);
      const { name, version } = readManifest(path);
      const source = isLink(path) ? ModSource.Link : existsSync(join(path, ".git")) ? ModSource.Git : ModSource.Folder;

      return { dir: path, folder, plugin: name, version, source };
    });
}

/** One plugin a marketplace.json lists. */
interface MarketplaceEntry {
  name: string;
  source: string;
}

const REBUILD_HINT = "delete it and run 'overbridge mods update' to rebuild it";

/** The plugins marketplace.json in `dir` lists; only the mods commands write it, so a launch loads only checked mods. `fix` says how to repair a bad file. */
function marketplaceEntries(dir: string, fix = REBUILD_HINT): MarketplaceEntry[] {
  const file = join(dir, MARKETPLACE_FILE);

  if (!existsSync(file)) {
    return [];
  }

  let parsed: unknown;

  try {
    parsed = JSON.parse(readFileSync(file, "utf8"));
  } catch (e) {
    throw new OverbridgeError(`${file} is not valid JSON (${errorMessage(e)}); ${fix}`);
  }

  const plugins = isJsonObject(parsed) && Array.isArray(parsed.plugins) ? parsed.plugins : [];

  return plugins.flatMap((p) => (isJsonObject(p) && isJsonString(p.name) && isJsonString(p.source) ? [{ name: p.name, source: p.source }] : []));
}

/** Settings that register `dir` as the directory marketplace `marketplace` and enable `plugins` from it; none for no plugins. */
function directorySettings(marketplace: string, dir: string, plugins: readonly string[]): PluginSettings {
  if (!plugins.length) {
    return {};
  }

  return {
    extraKnownMarketplaces: { [marketplace]: { source: { source: "directory", path: dir } } },
    enabledPlugins: Object.fromEntries(plugins.map((p) => [`${p}@${marketplace}`, true])),
  };
}

/** Claude settings that register the mods folder as a directory marketplace and enable each mod; a failure warns and loads none. */
export function modsSettings(dir?: string, warn: (msg: string) => void = () => {}): PluginSettings {
  try {
    const at = dir ?? configuredModsDir();

    return directorySettings(MODS_MARKETPLACE, at, marketplaceEntries(at).map((p) => p.name));
  } catch (e) {
    warn(`warning: could not load the Claude Code mods: ${errorMessage(e)}`);

    return {};
  }
}

/** The marketplace the installed package's `mods/` folder declares; each bundled mod is enabled as `<name>@${BUNDLED_MODS_MARKETPLACE}`. */
export const BUNDLED_MODS_MARKETPLACE = "overbridge-bundled-mods";

/** The mods that ship with overbridge, loaded in place from the installed package, so an upgrade brings their new versions. */
export const bundledModsDir = (pkg = packageRoot()) => join(pkg, "mods");

const REINSTALL_HINT = "reinstall overbridge";

/** The root config's `bundled-mods`; an unreadable root config leaves them on, as a launch must not fail on it. */
export function bundledModsEnabled(): boolean {
  try {
    return loadRootLayers().bundledMods;
  } catch {
    return true;
  }
}

/** The plugin names that `settings` enables from the user's mods marketplace. */
export function userModNames(settings: PluginSettings): Set<string> {
  const suffix = `@${MODS_MARKETPLACE}`;

  return new Set(Object.keys(settings.enabledPlugins ?? {}).flatMap((k) => (k.endsWith(suffix) ? [k.slice(0, -suffix.length)] : [])));
}

/**
 * Claude settings that load the bundled mods from `dir`, leaving out each one whose plugin name is in `overridden`
 * (a mod the user installed under that name wins, so it never loads twice). A failure warns and loads none.
 */
export function bundledModsSettings(dir = bundledModsDir(), overridden: ReadonlySet<string> = new Set(), warn: (msg: string) => void = () => {}): PluginSettings {
  try {
    const plugins = marketplaceEntries(dir, REINSTALL_HINT).map((p) => p.name).filter((p) => !overridden.has(p));

    return directorySettings(BUNDLED_MODS_MARKETPLACE, dir, plugins);
  } catch (e) {
    warn(`warning: could not load the mods bundled with overbridge: ${errorMessage(e)}`);

    return {};
  }
}

/** The bundled marketplace's entries, or why they can't be read. */
function readBundledEntries(dir: string): MarketplaceEntry[] | string {
  try {
    return marketplaceEntries(dir, REINSTALL_HINT);
  } catch (e) {
    return errorMessage(e);
  }
}

/** The bundled mod folders the package's marketplace lists but does not hold, leaving out `overridden` names, each with its fix. */
function bundledModProblems(dir = bundledModsDir(), overridden: ReadonlySet<string> = new Set()): string[] {
  const entries = readBundledEntries(dir);

  if (isJsonString(entries)) {
    return [entries];
  }

  return entries
    .filter((p) => !overridden.has(p.name))
    .map((p) => join(dir, p.source))
    .filter((folder) => !existsSync(folder))
    .map((folder) => `bundled mod folder ${folder} is missing. Reinstall overbridge.`);
}

/** Problems with the bundled mods a workspace Claude would load: none when `bundled-mods` is off, and none for a mod the user overrides. */
export function activeBundledModProblems(dir = bundledModsDir()): string[] {
  return bundledModsEnabled() ? bundledModProblems(dir, userModNames(modsSettings())) : [];
}