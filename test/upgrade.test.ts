import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ShadowState, shadowingMods, writeModsMarketplace } from "../src/mods";
import { commandFailure, installedVersion, MarketplaceStep, marketplaceStep, PACKAGE_NAME, upgrade, type UpgradeDeps } from "../src/upgrade";
import type { KnownMarketplace } from "../src/plugins";
import type { RunResult } from "../src/util";

const tmp = mkdtempSync(join(tmpdir(), "overbridge-upgrade-"));

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const failed = (stderr: string): RunResult => ({ ok: false, code: 1, stdout: "", stderr });

type JsonFile = Record<string, string | undefined | { name: string; source: string }[]>;

const writeJson = (path: string, value: JsonFile) => {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, JSON.stringify(value));
};

function makePlugin(dir: string, name: string, version?: string) {
  writeJson(join(dir, ".claude-plugin", "plugin.json"), { name, version });

  return dir;
}

/** A release as pnpm lays it out: its own versioned folder holding the plugins and a bundled compact-work mod. */
function makeRelease(store: string, version: string, bundledModVersion = "1.0.0") {
  const dir = join(store, `overbridge@${version}`);
  writeJson(join(dir, "package.json"), { name: PACKAGE_NAME, version });
  writeJson(join(dir, ".claude-plugin", "marketplace.json"), {
    name: "overbridge",
    plugins: [
      { name: "overbridge", source: "./plugin" },
      { name: "overbridge-review", source: "./plugin-review" },
    ],
  });
  makePlugin(join(dir, "mods", "compact-work"), "compact-work", bundledModVersion);
  writeJson(join(dir, "mods", ".claude-plugin", "marketplace.json"), {
    name: "overbridge-bundled-mods",
    plugins: [{ name: "compact-work", source: "./compact-work" }],
  });

  return dir;
}

let n = 0;

/** The marketplaces the fake `claude plugin marketplace list` reports. */
interface KnownList {
  value: KnownMarketplace[];
}

interface World {
  deps: UpgradeDeps;
  lines: string[];
  calls: string[][];
  link: string;
  store: string;
  known: KnownList;
  responses: Map<string, RunResult>;
}

function world(installed?: string, latest = "2.0.0"): World {
  const base = join(tmp, `w-${++n}`);
  const globalRoot = join(base, "global", "node_modules");
  const store = join(base, "store");
  const link = join(globalRoot, PACKAGE_NAME);
  mkdirSync(join(link, ".."), { recursive: true });

  if (installed !== undefined) {
    symlinkSync(makeRelease(store, installed), link);
  }

  const lines: string[] = [];
  const calls: string[][] = [];
  const known: KnownList = { value: [] };
  const responses = new Map<string, RunResult>();

  const run = (cmd: string[]): RunResult => {
    calls.push(cmd);
    const key = cmd.slice(0, 3).join(" ");
    const fixed = responses.get(key);

    if (fixed) {
      return fixed;
    }

    if (key === "pnpm root -g") {
      return ok(`${globalRoot}\n`);
    }

    if (key === `pnpm view ${PACKAGE_NAME}`) {
      return ok(latest);
    }

    if (key === "pnpm add -g") {
      const version = (cmd[3] ?? "").split("@").at(-1) ?? "";

      rmSync(link, { force: true });
      symlinkSync(makeRelease(store, version), link);

      return ok("done");
    }

    if (key === "claude plugin marketplace" && cmd[3] === "list") {
      return ok(JSON.stringify(known.value));
    }

    if (cmd[0] === "claude") {
      return cmd[2] === "validate" && existsSync(join(cmd[3] ?? "", "BAD")) ? failed("invalid") : ok("ok");
    }

    return ok(`ran ${cmd.slice(2).join(" ")}`);
  };

  const deps: UpgradeDeps = {
    run,
    out: (l) => lines.push(l),
    modsDir: join(base, "mods"),
    root: base,
    rootConfig: join(base, "config.yml"),
    bun: "bun",
  };

  return { deps, lines, calls, link, store, known, responses };
}

const commands = (calls: string[][], program: string) => calls.flatMap((c) => (c[0] === program ? [c.join(" ")] : []));

describe("upgrade", () => {
  test("installs the latest release, points the marketplace at its versioned folder and reinstalls each plugin", () => {
    const w = world("1.0.0");
    w.known.value = [{ name: "overbridge", source: "directory", path: join(w.store, "overbridge@1.0.0") }];

    expect(upgrade(undefined, w.deps)).toBe(0);

    const pkg = join(w.store, "overbridge@2.0.0");
    expect(installedVersion(w.link)).toBe("2.0.0");
    expect(commands(w.calls, "pnpm")).toContain(`pnpm add -g ${PACKAGE_NAME}@2.0.0`);
    expect(commands(w.calls, "claude")).toEqual([
      "claude plugin marketplace list --json",
      "claude plugin marketplace remove overbridge",
      `claude plugin marketplace add ${pkg}`,
      "claude plugin install --scope user overbridge@overbridge",
      "claude plugin update --scope user overbridge@overbridge",
      "claude plugin install --scope user overbridge-review@overbridge",
      "claude plugin update --scope user overbridge-review@overbridge",
    ]);
    expect(commands(w.calls, "bun")).toEqual([`bun ${pkg}/src/cli.ts mods ls`, `bun ${pkg}/src/cli.ts config check ${w.deps.rootConfig}`]);
  });

  test("skips the install when the version is current and keeps a marketplace already at it", () => {
    const w = world("2.0.0");
    w.known.value = [{ name: "overbridge", source: "directory", path: join(w.store, "overbridge@2.0.0") }];

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(commands(w.calls, "pnpm").some((c) => c.startsWith("pnpm add"))).toBe(false);
    expect(commands(w.calls, "claude").some((c) => c.includes("marketplace add") || c.includes("marketplace remove"))).toBe(false);
    expect(w.lines).toContain(`${PACKAGE_NAME}@2.0.0 is already installed`);
  });

  test("installs a version asked for, and refuses one that is not a version", () => {
    const w = world("1.0.0");

    expect(upgrade("v1.5.0", w.deps)).toBe(0);
    expect(installedVersion(w.link)).toBe("1.5.0");
    expect(commands(w.calls, "pnpm").some((c) => c.startsWith("pnpm view"))).toBe(false);
    expect(() => upgrade("latest; rm", w.deps)).toThrow("not a version");
  });

  test("stops on a registry pnpm cannot reach and says to connect the VPN", () => {
    const w = world("1.0.0");
    w.responses.set("pnpm add -g", failed("ERR_PNPM_META_FETCH_FAIL FetchError: request to https://registry.test failed, reason: ERR_SOCKET_TIMEOUT"));

    expect(() => upgrade(undefined, w.deps)).toThrow("connect it, then run 'overbridge upgrade' again");
    expect(commands(w.calls, "claude")).toEqual([]);
  });

  test("returns 1 when the new CLI rejects the root config, after the plugins are done", () => {
    const w = world("1.0.0");
    const run = w.deps.run;
    const deps = { ...w.deps, run: (cmd: string[]) => (cmd[2] === "config" ? failed("config.yml: unknown key x") : run(cmd)) };

    expect(upgrade(undefined, deps)).toBe(1);
    expect(w.lines.some((l) => l.includes("unknown key x"))).toBe(true);
  });

  test("removes a stale or dead user mod that shadows a bundled one, and keeps a newer one", () => {
    const w = world("1.0.0");
    const mods = w.deps.modsDir;
    makePlugin(join(mods, "compact-work"), "compact-work", "0.9.0");
    writeModsMarketplace(mods, { add: ["compact-work"] });

    upgrade(undefined, w.deps);

    expect(existsSync(join(mods, "compact-work"))).toBe(false);
    expect(readFileSync(join(mods, ".claude-plugin", "marketplace.json"), "utf8")).not.toContain("compact-work");
    expect(w.lines.some((l) => l.includes("is stale"))).toBe(true);
  });
});

describe("shadowingMods", () => {
  let dir: string;
  let bundled: string;
  const run = (cmd: string[]) => (existsSync(join(cmd[3] ?? "", "BAD")) ? failed("invalid") : ok());

  beforeEach(() => {
    dir = join(tmp, `mods-${++n}`);
    bundled = join(makeRelease(join(tmp, `store-${n}`), "2.0.0", "1.2.0"), "mods");
  });

  const judge = () => shadowingMods({ dir, run, out: () => {} }, bundled).map((s) => [s.folder, s.state]);

  test("judges a user mod by its version against the bundled one", () => {
    makePlugin(join(dir, "older"), "compact-work", "1.1.9");
    writeModsMarketplace(dir, { add: ["older"] });
    expect(judge()).toEqual([["older", ShadowState.Stale]]);

    makePlugin(join(dir, "older"), "compact-work", "1.3.0");
    expect(judge()).toEqual([["older", ShadowState.Newer]]);
  });

  test("calls a mod dead when its link target is gone or validation rejects it", () => {
    const target = makePlugin(join(tmp, `target-${n}`), "compact-work", "9.0.0");
    mkdirSync(dir, { recursive: true });
    symlinkSync(target, join(dir, "linked"));
    writeModsMarketplace(dir, { add: ["linked"] });
    writeFileSync(join(target, "BAD"), "");
    expect(judge()).toEqual([["linked", ShadowState.Dead]]);

    rmSync(target, { recursive: true });
    expect(judge()).toEqual([["linked", ShadowState.Dead]]);
    unlinkSync(join(dir, "linked"));
  });

  test("ignores user mods that share no name with a bundled one", () => {
    makePlugin(join(dir, "other"), "other", "1.0.0");
    writeModsMarketplace(dir, { add: ["other"] });
    expect(judge()).toEqual([]);
  });
});

describe("pure parts", () => {
  test("marketplaceStep keeps the same directory, replaces any other source and adds a missing one", () => {
    const at = (path: string) => [{ name: "overbridge", source: "directory", path }];
    expect(marketplaceStep(at("/a"), "overbridge", "/a")).toBe(MarketplaceStep.Keep);
    expect(marketplaceStep(at("/old"), "overbridge", "/a")).toBe(MarketplaceStep.Replace);
    expect(marketplaceStep([{ name: "overbridge", source: "github", repo: "x/y" }], "overbridge", "/a")).toBe(MarketplaceStep.Replace);
    expect(marketplaceStep([], "overbridge", "/a")).toBe(MarketplaceStep.Add);
  });

  test("commandFailure names the VPN only for a pnpm registry timeout", () => {
    expect(commandFailure(["pnpm", "view"], failed("ETIMEDOUT")).message).toContain("VPN");
    expect(commandFailure(["claude", "plugin"], failed("ETIMEDOUT")).message).not.toContain("VPN");
    expect(commandFailure(["pnpm", "add"], failed("ERR_PNPM_NO_MATCHING_VERSION")).message).toContain("ERR_PNPM_NO_MATCHING_VERSION");
  });
});
