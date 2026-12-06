import { describe, expect, test } from "bun:test";
import { buildOrder, graphBuild, type GraphBuildDeps, parseNxGraph } from "../src/graph-build";
import type { Json } from "../src/util";

const node = (...targets: string[]) => ({ type: "lib", data: { targets: Object.fromEntries(targets.map((t) => [t, {}])) } });
const dep = (source: string, target: string) => ({ source, target, type: "static" });

/** web -> feature -> ui -> util; docs has no build; tools -> util. */
const raw = (extra: Record<string, Json> = {}): Json => ({
  graph: {
    nodes: { web: node("build", "test"), feature: node("build"), ui: node("build"), util: node("build"), docs: node("test"), tools: node("build") },
    dependencies: { web: [dep("web", "feature"), dep("web", "ui")], feature: [dep("feature", "ui")], ui: [dep("ui", "util")], util: [], docs: [dep("docs", "util")], tools: [dep("tools", "util")] },
  },
  ...extra,
});

describe("parseNxGraph", () => {
  test("reads targets and dependencies", () => {
    const g = parseNxGraph(raw());
    expect(g?.targets.web).toEqual(["build", "test"]);
    expect(g?.deps.web).toEqual(["feature", "ui"]);
  });

  test("a file that is not a graph is undefined", () => {
    expect(parseNxGraph({ nodes: {} })).toBeUndefined();
    expect(parseNxGraph([])).toBeUndefined();
  });
});

describe("buildOrder", () => {
  const graph = parseNxGraph(raw())!;

  test("every project with the target, dependencies first", () => {
    const { projects } = buildOrder(graph, "build");
    expect(projects).toEqual(["util", "tools", "ui", "feature", "web"]);
    expect(projects.indexOf("util")).toBeLessThan(projects.indexOf("ui"));
    expect(projects.indexOf("ui")).toBeLessThan(projects.indexOf("feature"));
    expect(projects.indexOf("feature")).toBeLessThan(projects.indexOf("web"));
  });

  test("a named project brings the dependencies below it; only leaves them out", () => {
    expect(buildOrder(graph, "build", { projects: ["feature"] }).projects).toEqual(["util", "ui", "feature"]);
    expect(buildOrder(graph, "build", { projects: ["feature"], only: true }).projects).toEqual(["feature"]);
  });

  test("a named project with no such target is reported, and nothing runs for it", () => {
    const order = buildOrder(graph, "build", { projects: ["docs"] });
    expect(order.unknown).toEqual(["docs"]);
    expect(order.projects).toEqual([]);
  });

  test("a dependency with no such target is walked through to the ones below it", () => {
    const gap = parseNxGraph({ graph: { nodes: { app: node("build"), mid: node("test"), lib: node("build") }, dependencies: { app: [dep("app", "mid")], mid: [dep("mid", "lib")], lib: [] } } })!;
    expect(buildOrder(gap, "build").projects).toEqual(["lib", "app"]);
    expect(buildOrder(gap, "build", { projects: ["app"] }).projects).toEqual(["lib", "app"]);
  });

  test("the order is stable, and a cycle still ends", () => {
    const cyclic = parseNxGraph({ graph: { nodes: { a: node("build"), b: node("build") }, dependencies: { a: [dep("a", "b")], b: [dep("b", "a")] } } })!;
    expect(buildOrder(cyclic, "build").projects).toEqual(["a", "b"]);
  });
});

function fake(code: (cmd: string[]) => number, file: Json | undefined = raw(), affected: Json = ["ui", "docs"]) {
  const ran: string[][] = [];
  const outs: (string | undefined)[] = [];
  const logs: string[] = [];
  let removed = false;

  const deps: GraphBuildDeps = {
    step: async (cmd, stdout) => {
      ran.push(cmd);
      outs.push(stdout);

      return code(cmd);
    },
    read: (path) => (path.endsWith("a.json") || path.endsWith(".affected") ? affected : file),
    remove: () => {
      removed = true;
    },
    log: (l) => logs.push(l),
  };

  return { deps, ran, outs, logs, removed: () => removed };
}

describe("graphBuild", () => {
  test("reads the graph once, then runs each project as its own check in order", async () => {
    const f = fake(() => 0);
    expect(await graphBuild({ target: "build", projects: ["feature"], graphFile: "/t/g.json" }, f.deps)).toBe(0);
    expect(f.ran).toEqual([["nx", "graph", "--file=/t/g.json"], ["nx", "run", "util:build"], ["nx", "run", "ui:build"], ["nx", "run", "feature:build"]]);
    expect(f.removed()).toBe(true);
  });

  test("stops at the first failure and returns its code", async () => {
    const f = fake((cmd) => (cmd.join(" ") === "nx run ui:build" ? 2 : 0));
    expect(await graphBuild({ target: "build", graphFile: "/t/g.json" }, f.deps)).toBe(2);
    expect(f.ran.map((c) => c[2])).toEqual(["--file=/t/g.json", "util:build", "tools:build", "ui:build"]);
    expect(f.logs.at(-1)).toContain("stopped at ui:build (exit 2)");
    expect(f.ran.some((c) => c[2] === "feature:build")).toBe(false);
  });

  test("affected lists the projects with `nx show projects --affected`, drops those without the target, and builds the rest with what they need", async () => {
    const f = fake(() => 0);
    expect(await graphBuild({ target: "build", affected: true, base: "origin/main", graphFile: "/t/g.json", affectedFile: "/t/a.json" }, f.deps)).toBe(0);
    expect(f.ran[0]).toEqual(["nx", "graph", "--file=/t/g.json"]);
    expect(f.ran[1]).toEqual(["nx", "show", "projects", "--affected", "--base=origin/main", "--with-target=build", "--json"]);
    expect(f.outs[1]).toBe("/t/a.json");
    // docs is affected but has no build target: it is left out, not an error
    expect(f.ran.slice(2).map((c) => c[2])).toEqual(["util:build", "ui:build"]);
  });

  test("affected still checks the projects named with -p: an unknown one or one without the target fails", async () => {
    for (const named of ["docs", "nope"]) {
      const f = fake(() => 0);
      expect(await graphBuild({ target: "build", affected: true, projects: [named], graphFile: "/t/g.json" }, f.deps)).toBe(1);
      expect(f.logs.at(-1)).toContain(`no build target on ${named}`);
      expect(f.ran.filter((c) => c[1] === "run")).toEqual([]);
    }

    // a named project that is not affected is simply not built
    const f = fake(() => 0);
    expect(await graphBuild({ target: "build", affected: true, projects: ["tools"], graphFile: "/t/g.json" }, f.deps)).toBe(0);
    expect(f.ran.filter((c) => c[1] === "run")).toEqual([]);
  });

  test("affected fails when the list cannot be read", async () => {
    const f = fake((cmd) => (cmd[1] === "show" ? 4 : 0));
    expect(await graphBuild({ target: "build", affected: true, graphFile: "/t/g.json" }, f.deps)).toBe(4);
    const junk = fake(() => 0, raw(), { not: "a list" });
    expect(await graphBuild({ target: "build", affected: true, graphFile: "/t/g.json" }, junk.deps)).toBe(1);
    expect(junk.ran.filter((c) => c[0] === "nx" && c[1] === "run")).toEqual([]);
  });

  test("a graph that cannot be read, or a missing target, fails without running anything", async () => {
    const bad = fake(() => 3);
    expect(await graphBuild({ target: "build", graphFile: "/t/g.json" }, bad.deps)).toBe(3);
    expect(bad.ran).toHaveLength(1);
    const junk = fake(() => 0, { nope: 1 });
    expect(await graphBuild({ target: "build", graphFile: "/t/g.json" }, junk.deps)).toBe(1);
    const missing = fake(() => 0);
    expect(await graphBuild({ target: "build", projects: ["docs"], graphFile: "/t/g.json" }, missing.deps)).toBe(1);
    expect(missing.logs.at(-1)).toContain("no build target on docs");
    expect(missing.ran).toHaveLength(1);
  });
});
