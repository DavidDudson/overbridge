import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agentModsRefusal,
  BUNDLED_MODS_MARKETPLACE,
  bundledModsDir,
  bundledModProblems,
  bundledModsSettings,
  listMods,
  ModSource,
  MODS_MARKETPLACE,
  modsDir,
  modsMarketplace,
  modsSettings,
  userModNames,
  writeModsMarketplace,
} from "../src/mods";
import { root } from "../src/paths";
import { workspacePluginSettings } from "../src/plugins";
import { rootLayersFrom, parseYaml } from "../src/project-config";

const tmp = mkdtempSync(join(tmpdir(), "overbridge-mods-"));

afterAll(() => rmSync(tmp, { recursive: true, force: true }));

/** A plugin folder with a named plugin.json; `bad` makes the fake validator reject it. */
function makePlugin(dir: string, name: string, opts: { version?: string; bad?: boolean } = {}) {
  mkdirSync(join(dir, ".claude-plugin"), { recursive: true });
  writeFileSync(join(dir, ".claude-plugin", "plugin.json"), JSON.stringify({ name, version: opts.version }));

  if (opts.bad) {
    writeFileSync(join(dir, "BAD"), "");
  }

  return dir;
}

let n = 0;
let modsFolder = "";

beforeEach(() => {
  modsFolder = join(tmp, `mods-${++n}`);
});

/** Install `plugin` as the mod folder `folder` and list it in the marketplace, as `overbridge mods install` leaves it. */
function addMod(folder: string, plugin: string) {
  makePlugin(join(modsFolder, folder), plugin);
  writeModsMarketplace(modsFolder, { add: [folder] });
}

const marketplace = (dir: string) => JSON.parse(readFileSync(join(dir, ".claude-plugin", "marketplace.json"), "utf8"));

describe("modsDir", () => {
  test("defaults to mods in Claude's config folder", () => {
    expect(modsDir(undefined)).toBe(join(process.env.CLAUDE_CONFIG_DIR ?? "", "mods"));
  });

  test("expands ~ and ~/, keeps an absolute path, and resolves a relative one from the root", () => {
    expect(modsDir("~", "/home/u")).toBe("/home/u");
    expect(modsDir("rel/mods", "/home/u")).toBe(join(root(), "rel/mods"));
    expect(modsDir("~/m", "/home/u")).toBe("/home/u/m");
    expect(modsDir("/abs/mods", "/home/u")).toBe("/abs/mods");
  });

  test("comes from the root config's mods-dir", () => {
    expect(rootLayersFrom(parseYaml("mods-dir: ~/my-mods\n", "c.yml"), "c.yml").modsDir).toBe("~/my-mods");
    expect(rootLayersFrom(undefined, "c.yml").modsDir).toBeUndefined();
  });
});

describe("modsMarketplace", () => {
  test("leaves out a mod with no plugin name, and keeps the first folder on a name clash", () => {
    const mod = (folder: string, plugin?: string) => ({ dir: `/m/${folder}`, folder, plugin, source: ModSource.Folder });

    expect(modsMarketplace([mod("a", "x"), mod("b", "x"), mod("c")]).plugins).toEqual([{ name: "x", source: "./a" }]);
  });
});

describe("agentModsRefusal", () => {
  test("refuses an agent, even one that cleared CLAUDECODE, and lets the user through", () => {
    expect(agentModsRefusal({ CLAUDECODE: "1" }, [])).toContain("ask them to run this in a terminal outside Claude");
    expect(agentModsRefusal({}, ["bun", "zsh", "claude", "tmux"])).toContain("outside Claude");
    expect(agentModsRefusal({}, ["bun", "zsh", "tmux"])).toBeUndefined();
  });
});

describe("settings", () => {
  test("none without mods", () => {
    expect(modsSettings(join(tmp, "empty"))).toEqual({});
  });

  test("registers the mods folder and enables each mod, beside the overbridge plugins", () => {
    addMod("shiny", "shiny");
    const mods = modsSettings(modsFolder);

    const base = {
      extraKnownMarketplaces: { overbridge: { source: { source: "directory", path: "/pkg" } } },
      enabledPlugins: { "overbridge@overbridge": true },
    };

    expect(workspacePluginSettings(base, mods, {})).toEqual({
      extraKnownMarketplaces: {
        overbridge: { source: { source: "directory", path: "/pkg" } },
        [MODS_MARKETPLACE]: { source: { source: "directory", path: modsFolder } },
      },
      enabledPlugins: { "overbridge@overbridge": true, [`shiny@${MODS_MARKETPLACE}`]: true },
    });
    expect(workspacePluginSettings(base, {}, {})).toEqual(base);
  });

  test("warns and loads nothing when marketplace.json can't be read", () => {
    mkdirSync(join(modsFolder, ".claude-plugin", "marketplace.json"), { recursive: true });
    const warnings: string[] = [];

    expect(modsSettings(modsFolder, (m) => warnings.push(m))).toEqual({});
    expect(warnings[0]).toContain("could not load the Claude Code mods");
  });

  test("loads only what marketplace.json lists, not a folder added by hand", () => {
    addMod("kept", "kept");
    makePlugin(join(modsFolder, "by-hand"), "by-hand");

    expect(Object.keys(modsSettings(modsFolder).enabledPlugins ?? {})).toEqual([`kept@${MODS_MARKETPLACE}`]);
  });
});

describe("bundled mods", () => {
  const shipped = bundledModsDir();

  test("the package's mods/ marketplace lists every bundled mod under the bundled marketplace name", () => {
    const listed = marketplace(shipped);

    expect(listed.name).toBe(BUNDLED_MODS_MARKETPLACE);
    expect(listed.plugins).toEqual(modsMarketplace(listMods(shipped)).plugins);
    expect(listed.plugins.map((p: { name: string }) => p.name)).toContain("compact-work");
  });

  test("load in place from the package, unless the user has a mod with the same plugin name", () => {
    expect(bundledModsSettings(shipped)).toEqual({
      extraKnownMarketplaces: { [BUNDLED_MODS_MARKETPLACE]: { source: { source: "directory", path: shipped } } },
      enabledPlugins: Object.fromEntries(listMods(shipped).map((m) => [`${m.plugin}@${BUNDLED_MODS_MARKETPLACE}`, true])),
    });

    addMod("my-compact", "compact-work");
    const own = modsSettings(modsFolder);

    expect([...userModNames(own)]).toEqual(["compact-work"]);
    expect(Object.keys(bundledModsSettings(shipped, userModNames(own)).enabledPlugins ?? {})).not.toContain(`compact-work@${BUNDLED_MODS_MARKETPLACE}`);
  });

  test("none, with a warning, from a package whose mods marketplace is unreadable; none from one without mods/", () => {
    const broken = join(tmp, `broken-${n}`);
    mkdirSync(join(broken, ".claude-plugin", "marketplace.json"), { recursive: true });
    const warnings: string[] = [];

    expect(bundledModsSettings(broken, new Set(), (m) => warnings.push(m))).toEqual({});
    expect(warnings[0]).toContain("could not load the mods bundled with overbridge");
    expect(bundledModsSettings(join(tmp, "no-package"))).toEqual({});
  });

  test("workspace settings add them beside the overbridge plugins and the user's mods", () => {
    const base = { extraKnownMarketplaces: { overbridge: { source: { source: "directory", path: "/pkg" } } }, enabledPlugins: { "overbridge@overbridge": true } };
    const bundled = bundledModsSettings(shipped);
    const merged = workspacePluginSettings(base, {}, bundled);

    expect(merged.extraKnownMarketplaces?.[BUNDLED_MODS_MARKETPLACE]?.source.path).toBe(shipped);
    expect(merged.enabledPlugins?.[`compact-work@${BUNDLED_MODS_MARKETPLACE}`]).toBe(true);
    expect(merged.enabledPlugins?.["overbridge@overbridge"]).toBe(true);
  });
});

describe("bundled mods packaging and config", () => {
  test("the npm package and the flake ship mods/ beside the plugins", () => {
    const pkg = JSON.parse(readFileSync(join(import.meta.dir, "..", "package.json"), "utf8"));
    const flake = readFileSync(join(import.meta.dir, "..", "flake.nix"), "utf8");

    expect(pkg.files).toEqual(expect.arrayContaining(["src", "plugin", "plugin-review", ".claude-plugin", "mods"]));
    expect(flake).toMatch(/cp -r src [^\n]*\bmods\b/);
  });

  test("bundled-mods in the root config turns them off, and defaults to on", () => {
    expect(rootLayersFrom(parseYaml("bundled-mods: false\n", "c.yml"), "c.yml").bundledMods).toBe(false);
    expect(rootLayersFrom(undefined, "c.yml").bundledMods).toBe(true);
  });

  test("workspace settings by default leave out a bundled mod the user installed under the same name", () => {
    addMod("compact-dev", "compact-work");
    const enabled = Object.keys(workspacePluginSettings({}, modsSettings(modsFolder)).enabledPlugins ?? {});

    expect(enabled).toContain(`compact-work@${MODS_MARKETPLACE}`);
    expect(enabled).not.toContain(`compact-work@${BUNDLED_MODS_MARKETPLACE}`);
  });

  test("an unreadable bundled marketplace is a problem that says how to fix it", () => {
    const pkg = join(tmp, `badpkg-${n}`, "mods");
    mkdirSync(join(pkg, ".claude-plugin"), { recursive: true });
    writeFileSync(join(pkg, ".claude-plugin", "marketplace.json"), "{");

    expect(bundledModProblems(pkg)[0]).toContain("reinstall overbridge");
  });

  test("a listed bundled folder that is missing is a problem unless the user overrides it", () => {
    const pkg = join(tmp, `ovpkg-${n}`, "mods");
    makePlugin(join(pkg, "cw"), "cw");
    mkdirSync(join(pkg, ".claude-plugin"), { recursive: true });
    const plugins = [{ name: "cw", source: "./cw" }, { name: "gone", source: "./gone" }];
    writeFileSync(join(pkg, ".claude-plugin", "marketplace.json"), JSON.stringify({ name: BUNDLED_MODS_MARKETPLACE, plugins }));

    expect(bundledModProblems(pkg)).toEqual([`bundled mod folder ${join(pkg, "gone")} is missing. Reinstall overbridge.`]);
    expect(bundledModProblems(pkg, new Set(["gone"]))).toEqual([]);
  });
});
