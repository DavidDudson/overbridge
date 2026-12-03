import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString } from "./json";
import { bundledModsDir, removeShadowingMods, type Runner } from "./mods";
import { parseKnownMarketplaces, readMarketplace, type KnownMarketplace } from "./plugins";
import { OverbridgeError, type RunResult } from "./util";

/** The npm package overbridge is published as. */
export const PACKAGE_NAME = "@daviddudson/overbridge";

export const UPGRADE_USAGE = "usage: overbridge upgrade [<version>]";

/** What `upgrade` runs and where; tests pass a fake runner so no real pnpm or claude runs. */
export interface UpgradeDeps {
  run: Runner;
  out: (line: string) => void;
  /** The user's mods folder. */
  modsDir: string;
  /** The overbridge root, where the new CLI checks the root config. */
  root: string;
  /** The root config.yml the new CLI checks. */
  rootConfig: string;
  /** The bun that runs the newly installed CLI. */
  bun: string;
}

const VERSION_RE = /^\d+\.\d+\.\d+(?:-[\w.]+)?$/;

/** pnpm's words for a registry it could not reach, which on a private registry usually means the VPN is off. */
const UNREACHABLE_RE = /ERR_SOCKET_TIMEOUT|FetchError|ETIMEDOUT|ECONNREFUSED|ENOTFOUND|EAI_AGAIN/;

const outputOf = (r: RunResult) => [r.stdout, r.stderr].flatMap((s) => (s.trim() ? [s.trim()] : [])).join("\n");

const lastLine = (s: string) => s.trim().split("\n").at(-1)?.trim() ?? "";

/** The error for a failed command; a registry pnpm could not reach says to connect the VPN rather than retry. */
export function commandFailure(cmd: readonly string[], r: RunResult): OverbridgeError {
  const text = outputOf(r);
  const unreachable = UNREACHABLE_RE.exec(text)?.[0];

  if (cmd[0] === "pnpm" && unreachable !== undefined) {
    return new OverbridgeError(
      `\`${cmd.join(" ")}\` could not reach a package registry (${unreachable}). A registry on a private network needs its VPN: connect it, then run 'overbridge upgrade' again.`,
    );
  }

  return new OverbridgeError(`\`${cmd.join(" ")}\` failed:\n${text}`);
}

function must(deps: UpgradeDeps, cmd: string[]): string {
  const r = deps.run(cmd);

  if (!r.ok) {
    throw commandFailure(cmd, r);
  }

  return r.stdout;
}

/** The version in the package.json at `pkgDir`, or undefined when nothing is installed there. */
export function installedVersion(pkgDir: string): string | undefined {
  try {
    const pkg: unknown = JSON.parse(readFileSync(join(pkgDir, "package.json"), "utf8"));

    return isJsonObject(pkg) && isJsonString(pkg.version) ? pkg.version : undefined;
  } catch {
    return undefined;
  }
}

/** What to do with Claude's `name` marketplace so it points at `root`. */
export const MarketplaceStep = { Keep: "keep", Add: "add", Replace: "replace" } as const;

export type MarketplaceStep = (typeof MarketplaceStep)[keyof typeof MarketplaceStep];

/** Keep a marketplace already registered as the directory `root`, replace one from anywhere else, add a missing one. */
export function marketplaceStep(known: readonly KnownMarketplace[], name: string, root: string): MarketplaceStep {
  const current = known.find((m) => m.name === name);

  if (current === undefined) {
    return MarketplaceStep.Add;
  }

  return current.source === "directory" && current.path === root ? MarketplaceStep.Keep : MarketplaceStep.Replace;
}

/** Point the plugin marketplace at the install in `pkg` (pnpm's versioned folder), then install and update every plugin in it. */
function repointPlugins(pkg: string, deps: UpgradeDeps) {
  const marketplace = readMarketplace(pkg);

  if (isJsonString(marketplace)) {
    throw new OverbridgeError(`${marketplace}. Reinstall overbridge.`);
  }

  const known = parseKnownMarketplaces(must(deps, ["claude", "plugin", "marketplace", "list", "--json"]));
  const step = marketplaceStep(known, marketplace.name, pkg);

  if (step === MarketplaceStep.Replace) {
    must(deps, ["claude", "plugin", "marketplace", "remove", marketplace.name]);
  }

  if (step !== MarketplaceStep.Keep) {
    must(deps, ["claude", "plugin", "marketplace", "add", pkg]);
  }

  deps.out(step === MarketplaceStep.Keep ? `marketplace ${marketplace.name} already points at ${pkg}` : `marketplace ${marketplace.name} now points at ${pkg}`);

  marketplace.plugins.forEach((p) => {
    const id = `${p.name}@${marketplace.name}`;
    const install = deps.run(["claude", "plugin", "install", "--scope", "user", id]);
    const update = deps.run(["claude", "plugin", "update", "--scope", "user", id]);

    if (!install.ok && !update.ok) {
      throw new OverbridgeError(`could not install or update the ${id} plugin:\n${outputOf(install)}\n${outputOf(update)}`);
    }

    deps.out(`plugin ${id}: ${lastLine(update.ok ? update.stdout : install.stdout) || "up to date"}`);
  });
}

/** The version to install: the one asked for, else the registry's latest. */
function targetVersion(requested: string | undefined, deps: UpgradeDeps): string {
  if (requested !== undefined) {
    if (!VERSION_RE.test(requested.replace(/^v/, ""))) {
      throw new OverbridgeError(`'${requested}' is not a version such as 1.2.3. ${UPGRADE_USAGE}`);
    }

    return requested.replace(/^v/, "");
  }

  const latest = lastLine(must(deps, ["pnpm", "view", PACKAGE_NAME, "version"]));

  if (!VERSION_RE.test(latest)) {
    throw new OverbridgeError(`pnpm view ${PACKAGE_NAME} version printed '${latest}', not a version`);
  }

  return latest;
}

/**
 * `overbridge upgrade [version]`: install the release with pnpm, point the plugin marketplace at its versioned
 * folder, reinstall the plugins, remove user mods that shadow a bundled one and are dead or stale, then have the
 * new CLI list the mods and check the root config. Returns the exit code.
 */
export function upgrade(requested: string | undefined, deps: UpgradeDeps): number {
  const link = join(lastLine(must(deps, ["pnpm", "root", "-g"])), PACKAGE_NAME);
  const before = installedVersion(link);
  const target = targetVersion(requested, deps);

  if (before === target) {
    deps.out(`${PACKAGE_NAME}@${target} is already installed`);
  } else {
    deps.out(`installing ${PACKAGE_NAME}@${target} (installed: ${before ?? "none"})`);
    must(deps, ["pnpm", "add", "-g", `${PACKAGE_NAME}@${target}`]);
  }

  if (!existsSync(link)) {
    throw new OverbridgeError(`pnpm reported success, but ${link} does not exist; check 'pnpm root -g'`);
  }

  const pkg = realpathSync(link);
  repointPlugins(pkg, deps);

  removeShadowingMods(bundledModsDir(pkg), { dir: deps.modsDir, run: deps.run, out: deps.out }).forEach((m) =>
    deps.out(`warning: mod ${m.folder} overrides the bundled ${m.plugin} (${m.detail}); remove it with 'overbridge mods rm ${m.folder}' to use the bundled one`),
  );

  const cli = join(pkg, "src", "cli.ts");

  const checks = [
    ["mods", "ls"],
    ["config", "check", deps.rootConfig],
  ].map((args) => {
    const r = deps.run([deps.bun, cli, ...args], { cwd: deps.root });
    deps.out(r.ok ? outputOf(r) : commandFailure(["overbridge", ...args], r).message);

    return r.ok;
  });

  deps.out(
    `overbridge ${before ?? "none"} -> ${target}. Running Claude sessions keep the old plugins until they restart; the old package folder stays until 'pnpm store prune'.`,
  );

  return checks.every(Boolean) ? 0 : 1;
}
