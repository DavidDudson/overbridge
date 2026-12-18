import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SHADOWED_DIR, ShadowState, shadowingMods, writeModsMarketplace } from "../src/mods";
import { commandFailure, findInstalls, installCandidates, installedVersion, MarketplaceStep, marketplaceStep, PACKAGE_NAME, upgrade, type UpgradeDeps } from "../src/upgrade";
import type { KnownMarketplace } from "../src/plugins";
import type { RunResult } from "../src/util";

// realpath, since upgrade compares the realpath of the install with the paths these tests build (macOS /var is a link)
const tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-upgrade-")));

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

let folderCount = 0;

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
  globalRoot: string;
}

const PnpmLayout = { Flat: "flat", Isolated: "isolated" } as const;

type PnpmLayout = (typeof PnpmLayout)[keyof typeof PnpmLayout];

function world(installed?: string, latest = "2.0.0", layout: PnpmLayout = PnpmLayout.Flat): World {
  const base = join(tmp, `w-${++folderCount}`);
  const globalRoot = layout === PnpmLayout.Flat ? join(base, "global", "node_modules") : join(base, "global", "v11");
  const store = join(base, "store");
  const link = layout === PnpmLayout.Flat ? join(globalRoot, PACKAGE_NAME) : join(globalRoot, "a1b2c3", "node_modules", PACKAGE_NAME);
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
    bundledEnabled: true,
    modsRefusal: undefined,
    running: join(store, "running"),
  };

  return { deps, lines, calls, link, store, known, responses, globalRoot };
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

  test("rolls back a failed marketplace add to the previous one", () => {
    const w = world("1.0.0");
    const old = join(w.store, "overbridge@1.0.0");
    w.known.value = [{ name: "overbridge", source: "directory", path: old }];
    const run = w.deps.run;
    const deps = { ...w.deps, run: (cmd: string[]) => (cmd[3] === "add" && cmd[4] !== old ? failed("bad marketplace") : run(cmd)) };

    expect(() => upgrade(undefined, deps)).toThrow(`The previous marketplace (${old}) was added back.`);
    expect(commands(w.calls, "claude")).toContain(`claude plugin marketplace add ${old}`);
  });

  test("goes on when only one of install and update fails a plugin, and stops when both fail", () => {
    const w = world("2.0.0");
    w.responses.set("claude plugin install", failed("already installed"));
    expect(upgrade(undefined, w.deps)).toBe(0);

    w.responses.set("claude plugin update", failed("not found"));
    expect(() => upgrade(undefined, w.deps)).toThrow("could not install or update the overbridge@overbridge plugin");
  });

  test("warns when the running overbridge is not the pnpm install", () => {
    const w = world("2.0.0");
    upgrade(undefined, w.deps);
    expect(w.lines.some((l) => l.startsWith("warning: this overbridge runs from"))).toBe(true);

    const same = world("2.0.0");
    upgrade(undefined, { ...same.deps, running: join(same.store, "overbridge@2.0.0") });
    expect(same.lines.some((l) => l.startsWith("warning: this overbridge runs from"))).toBe(false);
  });
});

describe("upgrade on pnpm 11+, one install folder per global package", () => {
  test("finds the install under <root>/<install>/node_modules and upgrades it", () => {
    const w = world("1.0.0", "2.0.0", PnpmLayout.Isolated);

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(w.lines).toContain(`installing ${PACKAGE_NAME}@2.0.0 (installed: 1.0.0)`);
    expect(commands(w.calls, "bun")[0]).toBe(`bun ${join(w.store, "overbridge@2.0.0")}/src/cli.ts mods ls`);
  });

  test("skips the install when the isolated install is current", () => {
    const w = world("2.0.0", "2.0.0", PnpmLayout.Isolated);

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(commands(w.calls, "pnpm").some((c) => c.startsWith("pnpm add"))).toBe(false);
  });

  test("picks the copy at the target version when pnpm leaves an older install folder behind", () => {
    const w = world("1.0.0", "2.0.0", PnpmLayout.Isolated);
    const run = w.deps.run;
    const fresh = join(w.globalRoot, "d4e5f6", "node_modules", PACKAGE_NAME);

    const deps = {
      ...w.deps,
      run: (cmd: string[]) => {
        if (cmd.slice(0, 3).join(" ") !== "pnpm add -g") {
          return run(cmd);
        }

        mkdirSync(join(fresh, ".."), { recursive: true });
        symlinkSync(makeRelease(w.store, "2.0.0"), fresh);

        return ok("done");
      },
    };

    expect(upgrade(undefined, deps)).toBe(0);
    expect(installedVersion(w.link)).toBe("1.0.0");
    expect(commands(w.calls, "bun")[0]).toBe(`bun ${join(w.store, "overbridge@2.0.0")}/src/cli.ts mods ls`);
  });

  test("on a downgrade, picks the copy at the requested version over a newer one and warns about the newer one", () => {
    const w = world("2.0.0", "2.0.0", PnpmLayout.Isolated);
    const run = w.deps.run;
    const fresh = join(w.globalRoot, "d4e5f6", "node_modules", PACKAGE_NAME);

    const deps = {
      ...w.deps,
      run: (cmd: string[]) => {
        if (cmd.slice(0, 3).join(" ") !== "pnpm add -g") {
          return run(cmd);
        }

        mkdirSync(join(fresh, ".."), { recursive: true });
        symlinkSync(makeRelease(w.store, "1.0.0"), fresh);

        return ok("done");
      },
    };

    expect(upgrade("1.0.0", deps)).toBe(0);
    expect(commands(w.calls, "bun")[0]).toBe(`bun ${join(w.store, "overbridge@1.0.0")}/src/cli.ts mods ls`);
    expect(w.lines).toContain(`warning: another ${PACKAGE_NAME}@2.0.0 is installed at ${w.link}; using ${fresh}`);
  });

});

describe("upgrade on pnpm 11+, picking the copy pnpm wrote", () => {
  test("picks the copy pnpm just wrote over a leftover at the same version that sorts first", () => {
    const w = world("1.0.0", "2.0.0", PnpmLayout.Isolated);
    const run = w.deps.run;
    const leftover = join(w.globalRoot, "000", "node_modules", PACKAGE_NAME);
    const leftoverRelease = makeRelease(join(w.store, "leftover"), "2.0.0");
    mkdirSync(join(leftover, ".."), { recursive: true });
    symlinkSync(leftoverRelease, leftover);
    const fresh = join(w.globalRoot, "fff", "node_modules", PACKAGE_NAME);
    const freshRelease = join(w.store, "fresh", "overbridge@2.0.0");

    const deps = {
      ...w.deps,
      run: (cmd: string[]) => {
        if (cmd.slice(0, 3).join(" ") !== "pnpm add -g") {
          return run(cmd);
        }

        mkdirSync(join(fresh, ".."), { recursive: true });
        symlinkSync(makeRelease(join(w.store, "fresh"), "2.0.0"), fresh);

        return ok("done");
      },
    };

    expect(upgrade(undefined, deps)).toBe(0);
    expect(commands(w.calls, "bun")[0]).toBe(`bun ${freshRelease}/src/cli.ts mods ls`);
    expect(w.lines).toContain(`warning: another ${PACKAGE_NAME}@2.0.0 is installed at ${leftover}; using ${fresh}`);
  });

  test("picks a link pnpm retargeted to a new folder at the same version", () => {
    const w = world("2.0.0", "2.0.0", PnpmLayout.Isolated);
    const run = w.deps.run;
    const leftover = join(w.globalRoot, "000", "node_modules", PACKAGE_NAME);
    mkdirSync(join(leftover, ".."), { recursive: true });
    symlinkSync(makeRelease(join(w.store, "leftover"), "2.0.0"), leftover);
    const rewritten = join(w.store, "rewritten", "overbridge@2.0.0");

    const deps = {
      ...w.deps,
      run: (cmd: string[]) => {
        if (cmd.slice(0, 3).join(" ") !== "pnpm add -g") {
          return run(cmd);
        }

        rmSync(w.link, { force: true });
        symlinkSync(makeRelease(join(w.store, "rewritten"), "2.0.0"), w.link);

        return ok("done");
      },
    };

    expect(upgrade(undefined, deps)).toBe(0);
    expect(commands(w.calls, "bun")[0]).toBe(`bun ${rewritten}/src/cli.ts mods ls`);
  });

  test("runs pnpm add when the target is installed but another copy sits beside it", () => {
    const w = world("2.0.0", "2.0.0", PnpmLayout.Isolated);
    const older = join(w.globalRoot, "0ld", "node_modules", PACKAGE_NAME);
    mkdirSync(join(older, ".."), { recursive: true });
    symlinkSync(makeRelease(w.store, "1.0.0"), older);

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(commands(w.calls, "pnpm")).toContain(`pnpm add -g ${PACKAGE_NAME}@2.0.0`);
  });

  test("fails naming the folders it looked in when pnpm installed nothing", () => {
    const w = world("1.0.0", "2.0.0", PnpmLayout.Isolated);
    w.responses.set("pnpm add -g", ok("done"));

    expect(() => upgrade(undefined, w.deps)).toThrow(`pnpm reported success, but no ${PACKAGE_NAME}@2.0.0 is under ${w.globalRoot}`);
  });
});

describe("findInstalls", () => {
  const layouts = () => {
    const base = join(tmp, `find-${++folderCount}`);
    const store = join(base, "store");
    const root = join(base, "root");
    const flat = join(root, PACKAGE_NAME);
    const isolated = join(root, "abc", "node_modules", PACKAGE_NAME);
    mkdirSync(join(flat, ".."), { recursive: true });
    mkdirSync(join(isolated, ".."), { recursive: true });
    mkdirSync(join(root, "other", "node_modules"), { recursive: true });

    return { base, root, flat, isolated, oldRelease: makeRelease(store, "1.9.0"), newRelease: makeRelease(store, "1.10.0") };
  };

  test("lists both layouts newest first, comparing versions as semver (1.10.0 before 1.9.0)", () => {
    const l = layouts();
    symlinkSync(l.oldRelease, l.flat);
    symlinkSync(l.newRelease, l.isolated);

    expect(findInstalls(l.root)).toEqual([
      { link: l.isolated, version: "1.10.0", realPath: l.newRelease },
      { link: l.flat, version: "1.9.0", realPath: l.oldRelease },
    ]);
  });

  test("returns none for a missing root", () => {
    expect(findInstalls(join(layouts().base, "missing"))).toEqual([]);
  });

  test("installCandidates falls back to the flat path when the root is missing", () => {
    const missing = join(layouts().base, "missing");

    expect(installCandidates(missing)).toEqual([join(missing, PACKAGE_NAME)]);
  });
});

describe("upgrade and shadowing user mods", () => {
  const listed = (mods: string) => readFileSync(join(mods, ".claude-plugin", "marketplace.json"), "utf8").includes("compact-work");

  function withUserMod(version: string) {
    const w = world("1.0.0");
    makePlugin(join(w.deps.modsDir, "compact-work"), "compact-work", version);
    writeModsMarketplace(w.deps.modsDir, { add: ["compact-work"] });

    return w;
  }

  test("moves a stale mod folder aside, deleting nothing, so the bundled one loads", () => {
    const w = withUserMod("0.9.0");
    const mods = w.deps.modsDir;

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(existsSync(join(mods, "compact-work"))).toBe(false);
    expect(readdirSync(join(mods, SHADOWED_DIR)).some((f) => f.startsWith("compact-work-"))).toBe(true);
    expect(listed(mods)).toBe(false);
    expect(w.lines.some((l) => l.includes("is stale") && l.includes("moved"))).toBe(true);
  });

  test("keeps a newer mod and warns", () => {
    const w = withUserMod("9.0.0");

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(existsSync(join(w.deps.modsDir, "compact-work"))).toBe(true);
    expect(listed(w.deps.modsDir)).toBe(true);
    expect(w.lines.some((l) => l.startsWith("warning: mod compact-work overrides the bundled compact-work"))).toBe(true);
  });

  test("drops the entry of a mod whose folder is gone", () => {
    const w = world("1.0.0");
    makePlugin(join(w.deps.modsDir, "compact-work"), "compact-work", "1.0.0");
    writeModsMarketplace(w.deps.modsDir, { add: ["compact-work"] });
    rmSync(join(w.deps.modsDir, "compact-work"), { recursive: true });

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(listed(w.deps.modsDir)).toBe(false);
  });

  test("removes only the link of a dead linked mod", () => {
    const w = world("1.0.0");
    const target = makePlugin(join(w.store, "dev-compact-work"), "compact-work", "1.0.0");
    mkdirSync(w.deps.modsDir, { recursive: true });
    symlinkSync(target, join(w.deps.modsDir, "compact-work"));
    writeModsMarketplace(w.deps.modsDir, { add: ["compact-work"] });
    rmSync(join(target, ".claude-plugin"), { recursive: true });

    expect(upgrade(undefined, w.deps)).toBe(0);
    expect(lstatSync(join(w.deps.modsDir, "compact-work"), { throwIfNoEntry: false })).toBeUndefined();
    expect(existsSync(target)).toBe(true);
  });

  test("leaves mods alone under an agent, and when bundled mods are off", () => {
    const agent = withUserMod("0.9.0");
    upgrade(undefined, { ...agent.deps, modsRefusal: "only the user may change mods" });
    expect(existsSync(join(agent.deps.modsDir, "compact-work"))).toBe(true);
    expect(agent.lines.some((l) => l.startsWith("mods left alone: only the user may change mods"))).toBe(true);

    const off = withUserMod("0.9.0");
    upgrade(undefined, { ...off.deps, bundledEnabled: false });
    expect(existsSync(join(off.deps.modsDir, "compact-work"))).toBe(true);
  });
});

describe("shadowingMods", () => {
  let dir: string;
  let store: string;

  beforeEach(() => {
    dir = join(tmp, `mods-${++folderCount}`);
    store = join(tmp, `store-${folderCount}`);
  });

  const judge = (bundledVersion = "1.2.0") => shadowingMods(dir, join(makeRelease(store, "2.0.0", bundledVersion), "mods")).map((s) => [s.folder, s.state]);

  test.each([
    ["1.1.9", "1.2.0", ShadowState.Stale],
    ["1.2.0", "1.2.0", ShadowState.Stale],
    ["1.2.1", "1.2.0", ShadowState.Newer],
    ["v1.3.0", "1.2.0", ShadowState.Newer],
    [undefined, "1.2.0", ShadowState.Stale],
    ["1.3.0", undefined, ShadowState.Stale],
  ])("a user mod at %p against a bundled %p is %p", (user, bundled, expected) => {
    makePlugin(join(dir, "mine"), "compact-work", user);
    writeModsMarketplace(dir, { add: ["mine"] });
    const base = join(makeRelease(store, "2.0.0"), "mods");
    makePlugin(join(base, "compact-work"), "compact-work", bundled);

    expect(shadowingMods(dir, base).map((s) => s.state)).toEqual([expected]);
  });

  test("calls a mod dead when its link target is gone", () => {
    const target = makePlugin(join(tmp, `target-${folderCount}`), "compact-work", "9.0.0");
    mkdirSync(dir, { recursive: true });
    symlinkSync(target, join(dir, "linked"));
    writeModsMarketplace(dir, { add: ["linked"] });
    rmSync(target, { recursive: true });

    expect(judge()).toEqual([["linked", ShadowState.Dead]]);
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
