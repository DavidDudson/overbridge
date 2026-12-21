import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { currentWorkspace, envVar, packageRoot, realPath, root, UNRESOLVABLE } from "../src/paths";

const KEYS = ["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME", "OVERBRIDGE_SESSION", "OVERBRIDGE_PACKAGE"];
let saved: Record<string, string | undefined>;
let tmp: string;

beforeEach(() => {
  saved = Object.fromEntries(KEYS.map((k) => [k, process.env[k]]));

  for (const k of KEYS) delete process.env[k];
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-paths-")));
});

afterEach(() => {
  for (const k of KEYS) saved[k] === undefined ? delete process.env[k] : (process.env[k] = saved[k]);
  rmSync(tmp, { recursive: true, force: true });
});

describe("env", () => {
  test("OVERBRIDGE_* names the root, the workspace and the session", () => {
    process.env.OVERBRIDGE_ROOT = tmp;
    process.env.OVERBRIDGE_NAME = "ws7";
    expect(root()).toBe(tmp);
    expect(currentWorkspace("/nowhere")).toBe("ws7");
    expect(envVar("SESSION")).toBeUndefined();
  });
});

describe("packageRoot", () => {
  const COMPILED = "file:///$bunfs/root/overbridge";

  test("a source run is the repo root", () => {
    expect(packageRoot()).toBe(join(import.meta.dir, ".."));
  });

  test("OVERBRIDGE_PACKAGE overrides it", () => {
    process.env.OVERBRIDGE_PACKAGE = tmp;
    expect(packageRoot()).toBe(tmp);
  });

  test("a compiled binary finds the marketplace above its bin folder", () => {
    mkdirSync(join(tmp, "bin"));
    mkdirSync(join(tmp, ".claude-plugin"));
    writeFileSync(join(tmp, ".claude-plugin", "marketplace.json"), "{}");
    writeFileSync(join(tmp, "bin", "overbridge"), "");
    expect(packageRoot(COMPILED, join(tmp, "bin", "overbridge"))).toBe(tmp);
  });

  test("a compiled binary with no marketplace above it falls back to its virtual root", () => {
    mkdirSync(join(tmp, "bin"));
    writeFileSync(join(tmp, "bin", "overbridge"), "");
    expect(packageRoot(COMPILED, join(tmp, "bin", "overbridge"))).toBe("/$bunfs");
  });
});

describe("symlinked root", () => {
  test("root resolves symlinks so a real cwd inside it names the workspace", () => {
    const real = join(tmp, "real");
    mkdirSync(join(real, "ws1", "app"), { recursive: true });
    const link = join(tmp, "link");
    symlinkSync(real, link);
    process.env.OVERBRIDGE_ROOT = link;
    expect(root()).toBe(real);
    expect(currentWorkspace(join(real, "ws1", "app"))).toBe("ws1");
  });

  test("a root that does not exist yet is returned as given", () => {
    process.env.OVERBRIDGE_ROOT = join(tmp, "missing");
    expect(root()).toBe(join(tmp, "missing"));
  });
});

describe("realPath", () => {
  let dir: string;
  beforeEach(() => {
    dir = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-realpath-")));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("keeps a missing tail below the deepest existing ancestor", () => {
    expect(realPath(join(dir, "a", "b", "c.md"))).toBe(join(dir, "a", "b", "c.md"));
  });

  test("resolves a symlinked directory above a missing tail", () => {
    mkdirSync(join(dir, "target"));
    symlinkSync(join(dir, "target"), join(dir, "link"));
    expect(realPath(join(dir, "link", "a", "b.md"))).toBe(join(dir, "target", "a", "b.md"));
  });

  test("is unresolvable through a dangling symlink, as the leaf or an ancestor", () => {
    symlinkSync(join(dir, "missing"), join(dir, "dangling"));
    expect(realPath(join(dir, "dangling"))).toBe(UNRESOLVABLE);
    expect(realPath(join(dir, "dangling", "x.md"))).toBe(UNRESOLVABLE);
  });
});
