import { readFileSync, rmSync } from "node:fs";
import { isRecord, isString, type Json } from "./util";

/**
 * `overbridge check <repo> --graph-build <target>`: one `nx run <project>:<target>` per project, each its own check, in project-graph
 * order (dependencies first), stopping at the first failure. A compound `run-many` or `affected` build starts every
 * project's compile in parallel; this keeps one compile going at a time and lets other workspaces' checks queue between them.
 * Pure over an injected step runner.
 */

/** The parts of `nx graph --file` this reads. */
export interface NxGraph {
  /** Project name to the names of its targets. */
  targets: Record<string, string[]>;
  /** Project name to the projects it depends on (inside the workspace). */
  deps: Record<string, string[]>;
}

/** The graph from the JSON `nx graph --file` wrote; undefined when the shape is wrong. */
export function parseNxGraph(raw: Json): NxGraph | undefined {
  if (!isRecord(raw) || !isRecord(raw.graph) || !isRecord(raw.graph.nodes)) return undefined;

  const targets: Record<string, string[]> = {};

  for (const [name, node] of Object.entries(raw.graph.nodes)) {
    const t = isRecord(node) && isRecord(node.data) && isRecord(node.data.targets) ? Object.keys(node.data.targets) : [];
    targets[name] = t;
  }

  const deps: Record<string, string[]> = {};

  if (isRecord(raw.graph.dependencies)) {
    for (const [name, list] of Object.entries(raw.graph.dependencies)) {
      deps[name] = Array.isArray(list) ? list.flatMap((d) => (isRecord(d) && isString(d.target) && d.target in targets ? [d.target] : [])) : [];
    }
  }

  return { targets, deps };
}

export interface OrderOptions {
  /** Start from these projects; their dependencies come first unless `only`. Unset: every project with the target. */
  projects?: readonly string[] | undefined;
  /** Leave out the dependencies of the named projects. */
  only?: boolean | undefined;
}

export interface Order {
  /** Projects to run, dependencies first; ties keep alphabetical order, so the order is stable. */
  projects: string[];
  /** Named projects the graph does not know, or that have no such target. */
  unknown: string[];
}

/** Projects with `target`, dependencies first (Kahn's algorithm over the selected set, alphabetical among ready ones). A cycle's members go last. */
export function buildOrder(graph: NxGraph, target: string, o: OrderOptions = {}): Order {
  const has = (p: string) => graph.targets[p]?.includes(target) === true;
  const named = o.projects;
  const unknown = (named ?? []).filter((p) => !has(p));
  const start = (named ?? Object.keys(graph.targets)).filter(has);
  const selected = new Set<string>();

  // dependencies without the target (a lib with no build) are walked through to the projects below them
  const seen = new Set<string>();

  const walk = (p: string) => {
    if (seen.has(p)) return;

    seen.add(p);

    if (has(p)) selected.add(p);

    if (o.only && named !== undefined) return;

    for (const d of graph.deps[p] ?? []) walk(d);
  };

  start.forEach(walk);

  // an edge p -> d when p depends on d through projects that have no target
  const reach = (p: string, acc = new Set<string>(), via = new Set<string>()): Set<string> => {
    for (const d of graph.deps[p] ?? []) {
      if (via.has(d)) continue;
      via.add(d);

      if (selected.has(d)) acc.add(d);
      else reach(d, acc, via);
    }

    return acc;
  };

  const need = new Map([...selected].map((p) => [p, reach(p)] as const));
  const done = new Set<string>();
  const out: string[] = [];

  while (out.length < selected.size) {
    const ready = [...selected].filter((p) => !done.has(p) && [...need.get(p)!].every((d) => done.has(d))).sort();
    const next = ready[0] ?? [...selected].filter((p) => !done.has(p)).sort()[0]!;
    done.add(next);
    out.push(next);
  }

  return { projects: out, unknown };
}

export interface GraphBuildOptions extends OrderOptions {
  target: string;
  /** Only projects affected since `base`. */
  affected?: boolean | undefined;
  base?: string | undefined;
  /** Where `nx graph --file` writes. */
  graphFile: string;
  /** Where `nx show projects --affected --json` output goes. */
  affectedFile?: string;
}

export interface GraphBuildDeps {
  /** Run one command as its own check, its stdout to `stdout` when given; resolves to its exit code. */
  step: (cmd: string[], stdout?: string) => Promise<number>;
  read: (file: string) => Json | undefined;
  remove: (file: string) => void;
  log: (line: string) => void;
}

/** The nx project name `nx run` takes; a name with a colon needs no quoting, since each word is its own argument. */
const runWord = (project: string, target: string) => `${project}:${target}`;

/** The projects `--affected` leaves to run, or the exit code to stop with. */
async function affectedProjects(o: GraphBuildOptions, graph: NxGraph, deps: GraphBuildDeps): Promise<{ projects: string[] } | { code: number }> {
  // `nx graph` does not report what is affected; `nx show projects --affected` does, and `--with-target` leaves out projects that cannot run it
  const file = o.affectedFile ?? `${o.graphFile}.affected`;
  const base = o.base ? [`--base=${o.base}`] : [];
  const showCode = await deps.step(["nx", "show", "projects", "--affected", ...base, `--with-target=${o.target}`, "--json"], file);
  const listed = showCode === 0 ? deps.read(file) : undefined;
  deps.remove(file);

  if (showCode !== 0) {
    deps.log(`overbridge check --graph-build: could not list the affected projects (exit ${showCode})`);

    return { code: showCode };
  }

  if (!Array.isArray(listed)) {
    deps.log("overbridge check --graph-build: `nx show projects --affected --json` did not print a list of projects");

    return { code: 1 };
  }

  // names given with -p are checked whether or not they are affected
  const missing = (o.projects ?? []).filter((p) => !graph.targets[p]?.includes(o.target));

  if (missing.length) {
    deps.log(`overbridge check --graph-build: no ${o.target} target on ${missing.join(", ")}`);

    return { code: 1 };
  }

  const affected = listed.filter(isString).filter((p) => graph.targets[p]?.includes(o.target));

  return { projects: o.projects ? affected.filter((p) => o.projects?.includes(p)) : affected };
}

/** Runs `target` for each project in order, one check each, stopping at the first failure; returns the exit code. */
async function runOrder(target: string, projects: readonly string[], deps: GraphBuildDeps): Promise<number> {
  deps.log(`overbridge check --graph-build: ${projects.length} ${target} runs, one at a time, dependencies first: ${projects.join(" -> ")}`);

  for (const [i, project] of projects.entries()) {
    deps.log(`overbridge check --graph-build: [${i + 1}/${projects.length}] nx run ${runWord(project, target)}`);
    const code = await deps.step(["nx", "run", runWord(project, target)]);

    if (code !== 0) {
      deps.log(`overbridge check --graph-build: stopped at ${project}:${target} (exit ${code}); ${projects.length - i - 1} later projects not run`);

      return code;
    }
  }

  return 0;
}

/** Read the graph (one check), then run each project's target (one check each), stopping at the first failure. Returns the exit code. */
export async function graphBuild(o: GraphBuildOptions, deps: GraphBuildDeps): Promise<number> {
  const graphCmd = ["nx", "graph", `--file=${o.graphFile}`];
  const graphCode = await deps.step(graphCmd);

  if (graphCode !== 0) {
    deps.log(`overbridge check --graph-build: could not read the project graph (\`${graphCmd.join(" ")}\` exited ${graphCode})`);

    return graphCode;
  }

  const raw = deps.read(o.graphFile);
  deps.remove(o.graphFile);
  const graph = raw === undefined ? undefined : parseNxGraph(raw);

  if (!graph) {
    deps.log(`overbridge check --graph-build: ${o.graphFile} is not an nx graph file`);

    return 1;
  }

  let projects = o.projects;

  if (o.affected) {
    const found = await affectedProjects(o, graph, deps);

    if ("code" in found) return found.code;
    projects = found.projects;
  }

  const order = buildOrder(graph, o.target, { projects, only: o.only });

  if (order.unknown.length) {
    deps.log(`overbridge check --graph-build: no ${o.target} target on ${order.unknown.join(", ")}`);

    return 1;
  }

  if (!order.projects.length) {
    deps.log(`overbridge check --graph-build: no project has a ${o.target} target${o.affected ? " among the affected ones" : ""}; nothing to run`);

    return 0;
  }

  return runOrder(o.target, order.projects, deps);
}

export const readGraphFile = (file: string): Json | undefined => {
  try {
    // SAFETY: JSON.parse yields JSON values only; parseNxGraph validates the shape before use.
    return JSON.parse(readFileSync(file, "utf8")) as Json;
  } catch {
    return undefined;
  }
};

export const removeGraphFile = (file: string) => rmSync(file, { force: true });
