import { describe, expect, test } from "bun:test";
import { check, uncheckedTool } from "../src/guard";
import { nxBuildOf, suggestCheck } from "../src/check-suggest";
import { DEFAULT_REQUIRE_CHECK, DEFAULT_REQUIRE_CHECK_SCRIPTS } from "../src/project-config";

const ctx = { root: "/r", ws: "w", home: "/h", repos: ["web"], extra: { readPaths: [], deny: [], requireCheck: DEFAULT_REQUIRE_CHECK, requireCheckScripts: DEFAULT_REQUIRE_CHECK_SCRIPTS } };
const refuse = (command: string, cwd = "/r/w/web") => check({ tool_name: "Bash", tool_input: { command }, cwd }, ctx);

describe("nxBuildOf", () => {
  test("reads the target, projects and affected base from each nx form", () => {
    expect(nxBuildOf(["run-many", "-t", "build", "-p", "a,b"])).toEqual({ target: "build", projects: ["a", "b"] });
    expect(nxBuildOf(["affected", "--targets=build", "--base=origin/main"])).toEqual({ target: "build", affected: true, base: "origin/main" });
    expect(nxBuildOf(["run", "web:build"])).toEqual({ target: "build", projects: ["web"] });
    expect(nxBuildOf(["build", "web"])).toEqual({ target: "build", projects: ["web"] });
    expect(nxBuildOf(["run-many", "-t", "test"])).toBeUndefined();
    // a configuration or any other option cannot go through --graph-build, so the call stays a plain check
    expect(nxBuildOf(["run", "web:build:production"])).toBeUndefined();
    expect(nxBuildOf(["build", "web", "--configuration=production"])).toBeUndefined();
    expect(nxBuildOf(["run-many", "-t", "build", "--parallel=3"])).toBeUndefined();
    expect(nxBuildOf(["graph"])).toBeUndefined();
  });
});

describe("suggestCheck", () => {
  test("a build target goes through --graph-build, one project at a time", () => {
    expect(suggestCheck("nx run-many -t build -p a,b", "nx", "web")).toBe("overbridge check web --graph-build build -p a,b");
    expect(suggestCheck("bunx nx affected -t build --base=origin/main", "nx", "web")).toBe("overbridge check web --graph-build build --affected --base origin/main");
    expect(suggestCheck("nx run web:build", "nx", "web")).toBe("overbridge check web --graph-build build -p web");
  });

  test("anything else keeps its words, with the runner and package manager dropped", () => {
    expect(suggestCheck("bunx nx run web:test --include=a.spec.ts", "nx", "web")).toBe("overbridge check web -- nx run web:test --include=a.spec.ts");
    expect(suggestCheck("bun x tsc --noEmit -p tools/tsconfig.json", "tsc", "web")).toBe("overbridge check web -- tsc --noEmit -p tools/tsconfig.json");
    expect(suggestCheck("pnpm test:unit --watch=false", "test:unit", "web")).toBe("overbridge check web -- pnpm run test:unit --watch=false");
    expect(suggestCheck("FOO=1 ngc -p tsconfig.app.json", "ngc", "web")).toBe("FOO=1 overbridge check web -- ngc -p tsconfig.app.json");
    expect(suggestCheck("nx run web:build:production", "nx", "web")).toBe("overbridge check web -- nx run web:build:production");
    expect(suggestCheck("bun run --filter web build", "build", "web")).toBe("overbridge check web -- bun --filter web run build");
    expect(suggestCheck("pnpm --filter web build", "build", "web")).toBe("overbridge check web -- pnpm --filter web run build");
  });
});

describe("the guard on Angular compiles", () => {
  test.each([
    "ngc -p tsconfig.app.json",
    "ng build web",
    "nx run-many -t build",
    "nx affected -t test --base=origin/main",
    "bunx nx run web:build",
    "bun x nx run web:build",
    "bun --cwd=/r/w/web x nx run web:build:production",
    "npx ng build",
    "pnpm dlx nx run web:build",
    "pnpm exec ngc -p tsconfig.json",
    "npm exec -- ng build",
    "tsc --noEmit -p tools/tsconfig.json",
    "sh -c 'cd web && nx build web'",
    "bash -lc \"nx run-many -t build\"",
    "env NX_DAEMON=false nx build web",
    "direnv exec . nx run web:build",
    "direnv exec /r/w/web ng build",
    "overbridge shell web -- nx run web:build",
    "nix develop -c nx run web:build",
    "nix develop --command bash -c 'nx build web'",
    "nix-shell --run 'ng build'",
    "devenv shell -- ngc -p tsconfig.json",
    "mise exec -- nx run web:build",
    "node ./node_modules/@angular/cli/bin/ng.js build",
    "node node_modules/.bin/ngc -p tsconfig.json",
    "node --max-old-space-size=8192 node_modules/nx/bin/nx.js run web:build",
    "sudo -u build nx build web",
    "timeout 600 ng build",
    "pnpm check",
    "bun run ci",
  ])("%s is refused with the exact check command", (command) => {
    const reason = refuse(command);
    expect(reason).toContain("overbridge check web");
    expect(reason).toContain("run exactly: ");
  });

  test("a build says --graph-build; a test keeps -- and the same words", () => {
    expect(refuse("nx run-many -t build -p a,b")).toContain("overbridge check web --graph-build build -p a,b");
    expect(refuse("bunx nx run web:test --include=a.spec.ts")).toContain("overbridge check web -- nx run web:test --include=a.spec.ts");
  });

  test("the sanctioned forms pass", () => {
    expect(refuse("overbridge check web -- nx run web:build")).toBeUndefined();
    expect(refuse("overbridge check web --graph-build build -p a,b")).toBeUndefined();
    expect(refuse("overbridge check web -- bunx nx run web:build")).toBeUndefined();
    expect(refuse("nx graph --file=/tmp/g.json")).toContain("overbridge check");
  });

  test("the repo comes from the folder, else the workspace's only repo, else a placeholder", () => {
    expect(refuse("ng build", "/r/w/web/apps/app")).toContain("overbridge check web -- ng build");
    expect(refuse("ng build", "/r/w")).toContain("overbridge check web -- ng build");
    const two = { ...ctx, repos: ["web", "api"] };
    expect(check({ tool_name: "Bash", tool_input: { command: "ng build" }, cwd: "/r/w" }, two)).toContain("overbridge check <repo> -- ng build");
  });

  test("a runner for something that is not a compile is still refused as a runner", () => {
    expect(refuse("bunx cowsay hi")).toContain("downloads and runs unpinned code");
  });

  test("uncheckedTool sees through the wrappers", () => {
    const run = (cmd: string) => uncheckedTool(cmd, DEFAULT_REQUIRE_CHECK, DEFAULT_REQUIRE_CHECK_SCRIPTS);
    expect(run("direnv exec . ngc")).toBe("ngc");
    expect(run("node node_modules/.bin/ngc -p x")).toBe("ngc");
    expect(run("echo nx build")).toBeUndefined();
    expect(run("overbridge check web -- ngc")).toBeUndefined();
  });
});
