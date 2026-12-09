import { readdirSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString } from "./json";
import { bundledModsDir, combinedOutput, removeShadowingMods, type Runner } from "./mods";
import { isMarketplaceAt, parseKnownMarketplaces, readMarketplace, type KnownMarketplace } from "./plugins";
import { OverbridgeError, type RunResult } from "./util";

/** The npm package overbridge is published as. */
export const PACKAGE_NAME = "@daviddudson/overbridge";

export const UPGRADE_USAGE = "usage: overbridge upgrade [<version>]";

/** What `upgrade` runs and where; tests pass a fake runner so no real pnpm or claude runs. */
export interface UpgradeDeps {
  run: Runner;
  out: (line: string) => void;
  modsDir: string;
  /** The working directory for the new CLI's checks. */
  root: string;
  rootConfig: string;
  bun: string;
  /** The root config's `bundled-mods`; false leaves shadowing user mods alone, since no bundled mod would replace them. */
  bundledEnabled: boolean;
  /** Why this process may not change the user's mods (it runs under an agent), or undefined when it may. */
  modsRefusal: string | undefined;
  /** The package folder this process runs from, to warn when PATH runs another install. */
  running: string;
}

const VERSION_RE = /^\d+\.\d+\.\d+(?:-[\w.]+)?$/;

/** pnpm's words for a registry it could not reach, which on a private registry usually means the VPN is off. */
const UNREACHABLE_RE = /ERR_SOCKET_TIMEOUT|FetchError|ETIMEDOUT|ECONNREFUSED|ENOTFOUND|EAI_AGAIN/;

const lastLine = (s: string) => s.trim().split("\n").at(-1)?.trim() ?? "";

/** The error for a failed command; a registry pnpm could not reach says to connect the VPN rather than retry. */
export function commandFailure(cmd: readonly string[], r: RunResult): OverbridgeError {
  const text = combinedOutput(r);
  const unreachable = UNREACHABLE_RE.exec(text)?.[0];

  if (cmd[0] === "pnpm" && unreachable !== undefined) {
    return new OverbridgeError(
      `\`${cmd.join(" ")}\` could not reach a package registry (${unreachable}). A registry on a private network needs its VPN: connect it, then run 'overbridge upgrade' again.`,
    );
  }

  return new OverbridgeError(`\`${cmd.join(" ")}\` failed:\n${text}`);
}

/** Run `cmd` and return its stdout, or throw `commandFailure`. */
function stdoutOf(deps: UpgradeDeps, cmd: string[]): string {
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

  return isMarketplaceAt(current, root) ? MarketplaceStep.Keep : MarketplaceStep.Replace;
}

/** Add `pkg` as a marketplace; when that fails after `previous` was removed, add `previous` back so Claude keeps working plugins. */
function addMarketplace(pkg: string, previous: KnownMarketplace | undefined, deps: UpgradeDeps) {
  const cmd = ["claude", "plugin", "marketplace", "add", pkg];
  const added = deps.run(cmd);

  if (added.ok) {
    return;
  }

  const source = previous?.path ?? previous?.repo ?? previous?.url;
  const restored = source !== undefined && deps.run(["claude", "plugin", "marketplace", "add", source]).ok;
  const after = source === undefined ? "" : restored ? ` The previous marketplace (${source}) was added back.` : ` Add the previous one back with 'claude plugin marketplace add ${source}'.`;

  throw new OverbridgeError(`${commandFailure(cmd, added).message}${after}`);
}

// pnpm 10 links the package at <root>/<name>; pnpm 11+ gives each global package its own <root>/<install>/node_modules/<name>
export function installCandidates(globalRoot: string): string[] {
  return [join(globalRoot, PACKAGE_NAME), ...isolatedInstalls(globalRoot).toSorted()];
}

function isolatedInstalls(globalRoot: string): string[] {
  try {
    return readdirSync(globalRoot)
      .filter((name) => !name.startsWith("@") && !name.startsWith("."))
      .map((name) => join(globalRoot, name, "node_modules", PACKAGE_NAME));
  } catch {
    return [];
  }
}

export interface Install {
  link: string;
  version: string;
  realPath: string;
}

export function findInstalls(globalRoot: string): Install[] {
  return installCandidates(globalRoot)
    .flatMap((link) => {
      const version = installedVersion(link);

      return version === undefined ? [] : [{ link, version, realPath: realpathSync(link) }];
    })
    .toSorted((a, b) => Bun.semver.order(b.version, a.version));
}

/** Point the plugin marketplace at the install in `pkg` (pnpm's versioned folder), then install and update every plugin in it. */
function repointPlugins(pkg: string, deps: UpgradeDeps) {
  const marketplace = readMarketplace(pkg);

  if (isJsonString(marketplace)) {
    throw new OverbridgeError(`${marketplace}. Reinstall overbridge.`);
  }

  const known = parseKnownMarketplaces(stdoutOf(deps, ["claude", "plugin", "marketplace", "list", "--json"]));
  const step = marketplaceStep(known, marketplace.name, pkg);

  if (step === MarketplaceStep.Replace) {
    stdoutOf(deps, ["claude", "plugin", "marketplace", "remove", marketplace.name]);
  }

  if (step !== MarketplaceStep.Keep) {
    addMarketplace(pkg, known.find((m) => m.name === marketplace.name), deps);
  }

  deps.out(step === MarketplaceStep.Keep ? `marketplace ${marketplace.name} already points at ${pkg}` : `marketplace ${marketplace.name} now points at ${pkg}`);

  marketplace.plugins.forEach((p) => {
    const id = `${p.name}@${marketplace.name}`;
    const install = deps.run(["claude", "plugin", "install", "--scope", "user", id]);
    const update = deps.run(["claude", "plugin", "update", "--scope", "user", id]);

    if (!install.ok && !update.ok) {
      throw new OverbridgeError(`could not install or update the ${id} plugin:\n${combinedOutput(install)}\n${combinedOutput(update)}`);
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

  const latest = lastLine(stdoutOf(deps, ["pnpm", "view", PACKAGE_NAME, "version"]));

  if (!VERSION_RE.test(latest)) {
    throw new OverbridgeError(`pnpm view ${PACKAGE_NAME} version printed '${latest}', not a version`);
  }

  return latest;
}

/** Take the user mods that shadow a bundled mod out of the way, or say why not. */
function clearShadowingMods(pkg: string, deps: UpgradeDeps) {
  if (!deps.bundledEnabled) {
    return;
  }

  if (deps.modsRefusal !== undefined) {
    deps.out(`mods left alone: ${deps.modsRefusal}. Run 'overbridge upgrade' there to clear user mods that shadow a bundled one.`);

    return;
  }

  removeShadowingMods(bundledModsDir(pkg), { dir: deps.modsDir, out: deps.out }).forEach((m) =>
    deps.out(`warning: mod ${m.folder} overrides the bundled ${m.plugin} (${m.detail}); remove it with 'overbridge mods rm ${m.folder}' to use the bundled one`),
  );
}

/**
 * `overbridge upgrade [version]`: install the release with pnpm, point the plugin marketplace at its versioned
 * folder, reinstall the plugins, move aside user mods that shadow a bundled one and are dead or stale, then have the
 * new CLI list the mods and check the root config. Returns the exit code.
 */
export function upgrade(requested: string | undefined, deps: UpgradeDeps): number {
  const globalRoot = lastLine(stdoutOf(deps, ["pnpm", "root", "-g"]));
  const previous = findInstalls(globalRoot);
  const before = previous[0]?.version;
  const target = targetVersion(requested, deps);

  if (previous.length === 1 && before === target) {
    deps.out(`${PACKAGE_NAME}@${target} is already installed`);
  } else {
    deps.out(`installing ${PACKAGE_NAME}@${target} (installed: ${before ?? "none"})`);
    stdoutOf(deps, ["pnpm", "add", "-g", `${PACKAGE_NAME}@${target}`]);
  }

  const installs = findInstalls(globalRoot);
  const atTarget = installs.filter((i) => i.version === target);
  const isNew = (i: Install) => !previous.some((p) => p.link === i.link && p.realPath === i.realPath);
  const installed = atTarget.find(isNew) ?? atTarget[0];

  if (installed === undefined) {
    throw new OverbridgeError(
      `pnpm reported success, but no ${PACKAGE_NAME}@${target} is under ${globalRoot} (looked in ${installCandidates(globalRoot).join(", ")}); check 'pnpm root -g' and 'pnpm ls -g'`,
    );
  }

  installs
    .filter((i) => i.realPath !== installed.realPath)
    .forEach((i) => deps.out(`warning: another ${PACKAGE_NAME}@${i.version} is installed at ${i.link}; using ${installed.link}`));

  const pkg = installed.realPath;
  repointPlugins(pkg, deps);
  clearShadowingMods(pkg, deps);

  const cli = join(pkg, "src", "cli.ts");

  const checks = [
    ["mods", "ls"],
    ["config", "check", deps.rootConfig],
  ].map((args) => {
    const r = deps.run([deps.bun, cli, ...args], { cwd: deps.root });
    deps.out(r.ok ? combinedOutput(r) : commandFailure(["overbridge", ...args], r).message);

    return r.ok;
  });

  if (deps.running !== pkg) {
    deps.out(`warning: this overbridge runs from ${deps.running}, not the pnpm install at ${pkg}; put the pnpm one first on PATH, or update the other install its own way`);
  }

  deps.out(`overbridge ${before ?? "none"} -> ${target}. Restart running Claude sessions: they still load the plugins from the previous folder.`);

  return checks.every(Boolean) ? 0 : 1;
}
