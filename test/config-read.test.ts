import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { loadRepoConfig, loadRootLayers, resolveCommitted, rootCiGates, rootMcpServers } from "../src/config-read";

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

describe("reading the config through ob", () => {
  test("root layers, regexes included", () => {
    const layers = loadRootLayers();

    expect(layers.defaults).toEqual({ ide: "zed", review: { "local-dir": ".reviews" } });
    expect(layers.watch.bots).toEqual([/^bot$/i]);
    expect(layers.guard.deny).toEqual([{ pattern: /rm -rf/, reason: "no" }]);
  });

  test("a repo's resolved config", () => {
    const worktree = join(dir, "ws", "app");

    mkdirSync(worktree, { recursive: true });
    writeFileSync(join(worktree, "overbridge.yml"), "commands: { lint: l }\n");

    const config = loadRepoConfig(worktree);

    expect(config.commands).toEqual({ test: "root-test", lint: "l" });
    expect(config.review.localDir).toBe(".reviews");
  });

  test("a committed copy, the root-only mcp servers and the gates", () => {
    expect(resolveCommitted("commands: { build: b }\n", "app", "overbridge.yml").commands).toEqual({ test: "root-test", build: "b" });
    expect(rootMcpServers("app")).toEqual(["lint"]);
    expect(rootCiGates("app", "acme")).toEqual(["^deploy"]);
  });

  test("a broken config throws the parser's message", () => {
    writeFileSync(join(dir, "config.yml"), "defualts: {}\n");

    expect(() => loadRootLayers()).toThrow("defualts: unknown key, did you mean 'defaults'?");
  });
});
