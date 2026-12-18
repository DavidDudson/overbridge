import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agentModsRefusal,
  BUNDLED_MODS_MARKETPLACE,
  bundledModsDir,
  bundledModsSettings,
  modsDir,
  modsSettings,
} from "../src/mods";
import { root } from "../src/paths";
import { workspacePluginSettings } from "../src/plugins";
import { rootLayersFrom, parseYaml } from "../src/project-config";

const tmp = mkdtempSync(join(tmpdir(), "overbridge-mods-"));

afterAll(() => rmSync(tmp, { recursive: true, force: true }));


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

  test("warns and loads nothing when marketplace.json can't be read", () => {
    const unreadable = join(tmp, "unreadable");

    mkdirSync(join(unreadable, ".claude-plugin", "marketplace.json"), { recursive: true });
    const warnings: string[] = [];

    expect(modsSettings(unreadable, (m) => warnings.push(m))).toEqual({});
    expect(warnings[0]).toContain("could not load the Claude Code mods");
  });
});

describe("bundled mods", () => {
  const shipped = bundledModsDir();

  test("none, with a warning, from a package whose mods marketplace is unreadable; none from one without mods/", () => {
    const broken = join(tmp, "broken");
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

});
