import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { loadRepoConfig as readRepo, loadRootLayers as readRoot, resolveCommitted, rootCiGates as readGates, rootMcpServers as readMcp } from "../src/config-read";
import { loadRepoConfig, loadRootLayers, parseYaml, resolveConfig, rootCiGates, rootMcpServers } from "../src/project-config";

const ROOT_YAML = `defaults:
  ide: zed
  review:
    local-dir: .reviews
owners:
  acme:
    ci:
      gates: ['^deploy']
    mcp-servers: [lint]
repos:
  app:
    commands: { test: root-test }
watch:
  bots: ['^bot$']
guard:
  deny:
    - pattern: 'rm -rf'
      reason: no
`;

let dir = "";
let before: string | undefined;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "overbridge-config-read-"));
  before = process.env.OVERBRIDGE_ROOT;
  process.env.OVERBRIDGE_ROOT = dir;
  writeFileSync(join(dir, "config.yml"), ROOT_YAML);
  writeFileSync(join(dir, "repos.toml"), '[repos.app]\nurl = "git@github.com:Acme/App.git"\n');
});

afterEach(() => {
  if (before === undefined) delete process.env.OVERBRIDGE_ROOT;
  else process.env.OVERBRIDGE_ROOT = before;
  rmSync(dir, { recursive: true, force: true });
});

describe("reading the config through ob matches the TypeScript parser", () => {
  test("root layers, regexes included", () => {
    expect(readRoot()).toEqual(loadRootLayers());
  });

  test("a repo's resolved config", () => {
    const worktree = join(dir, "ws", "app");

    mkdirSync(worktree, { recursive: true });
    writeFileSync(join(worktree, "overbridge.yml"), "commands: { lint: l }\n");

    expect(readRepo(worktree)).toEqual(loadRepoConfig(worktree));
  });

  test("a committed copy, the root-only mcp servers and the gates", () => {
    const text = "commands: { build: b }\n";

    expect(resolveCommitted(text, "app", "overbridge.yml")).toEqual(resolveConfig(parseYaml(text, "overbridge.yml"), "app", "overbridge.yml"));
    expect(readMcp("app")).toEqual(rootMcpServers("app"));
    expect(readGates("app", "acme")).toEqual(rootCiGates("app", loadRootLayers(), "acme"));
    expect(readGates("app", "acme")).toEqual(["^deploy"]);
  });

  test("a broken config throws the parser's message", () => {
    writeFileSync(join(dir, "config.yml"), "defualts: {}\n");

    expect(() => readRoot()).toThrow("defualts: unknown key, did you mean 'defaults'?");
  });
});
